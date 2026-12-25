import Foundation
import SwiftUI

// MARK: - 连接状态
//
// 全部来自唯一的 WxlikeClient 内核，不造假绿：
// 1. 实时长连接：subscribeEvents 注册 EventSink（Rust 专用分发线程回调，hop 回
//    MainActor）→ startRealtime 启动 protocol v3 WS；connected/disconnected/
//    reconnecting/rejected 事件即时更新状态条。
// 2. liveInfo() 周期探测：LiveState（signedOut/offline/online）与 Rust outbox 状态
//    是登录与可达性的服务端权威来源。

@MainActor
final class ConnectionStore: ObservableObject {
    enum Status: Equatable {
        case unknown
        case online
        case offline(String)
        case signedOut
        case coreFatal(String)

        var label: String {
            switch self {
            case .unknown: return "未知"
            case .online: return "已连接"
            case .offline: return "离线"
            case .signedOut: return "未登录"
            case .coreFatal: return "核心致命错误"
            }
        }
    }

    @Published var status: Status = .unknown
    @Published var lastRealtimeEvent: String = "尚未收到实时事件"
    @Published var liveInfo: LiveInfo?
    @Published var isProbing = false

    private weak var client: WxlikeClientGateway?
    private var probeTask: Task<Void, Never>?
    private var realtimeStarted = false

    /// 绑定唯一业务客户端并注册 EventSink（回调里 hop 回 MainActor 再改状态）。
    func attach(client: WxlikeClientGateway) async {
        self.client = client
        do {
            try await client.subscribeEvents { [weak self] raw in
                Task { @MainActor [weak self] in
                    self?.handleRealtime(raw)
                }
            }
        } catch {
            lastRealtimeEvent = "实时事件订阅失败：\(error.localizedDescription)"
        }
    }

    /// 启动实时连接（幂等）；未登录不启动，错误如实记录。
    func startRealtime() async {
        guard let client else { return }
        guard client.session().signedIn else {
            realtimeStarted = false
            return
        }
        do {
            try await client.startRealtime()
            realtimeStarted = true
            lastRealtimeEvent = "已请求启动实时连接"
        } catch {
            realtimeStarted = false
            lastRealtimeEvent = "实时启动失败：\(error.localizedDescription)"
        }
    }

    func markSignedOut() {
        realtimeStarted = false
        status = .signedOut
        lastRealtimeEvent = "已停止实时连接"
    }

    /// 周期探测（5s）。App 启动后调用；视图消失不强制取消（App 级单例）。
    func startPeriodicProbe() {
        guard probeTask == nil else { return }
        probeTask = Task { [weak self] in
            while !Task.isCancelled {
                await self?.probe()
                try? await Task.sleep(nanoseconds: 5_000_000_000)
            }
        }
    }

    func probe() async {
        isProbing = true
        defer { isProbing = false }

        guard let client else { return }
        do {
            let info = try await client.liveInfo()
            liveInfo = info
            apply(liveState: info.state, pumpError: info.pumpError)
        } catch let failure as CoreFailure {
            apply(clientError: failure)
        } catch {
            status = .offline(error.localizedDescription)
        }
    }

    func reconnect() async {
        guard let client else { return }
        do {
            let info = try await client.connect()
            liveInfo = info
            apply(liveState: info.state, pumpError: info.pumpError)
            await startRealtime()
        } catch {
            status = .offline(error.localizedDescription)
        }
        await probe()
    }

    // MARK: - 实时事件（@MainActor 消费，WxlikeClient 输出 JSON 字符串）

    private func handleRealtime(_ raw: String) {
        guard let data = raw.data(using: .utf8),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let kind = object["kind"] as? String else {
            lastRealtimeEvent = "实时未解析事件：\(String(raw.prefix(100)))"
            return
        }
        switch kind {
        case "realtime.connected":
            status = .online
            lastRealtimeEvent = "实时已连接"
        case "realtime.message":
            lastRealtimeEvent = "收到实时消息"
        case "realtime.disconnected":
            let reason = object["reason"] as? String ?? ""
            status = .offline(reason.isEmpty ? "实时连接断开，重连中" : reason)
            lastRealtimeEvent = "实时断开：\(reason)"
        case "realtime.reconnecting":
            let attempt = object["attempt"] as? Int ?? 0
            lastRealtimeEvent = "实时重连中（第 \(attempt) 次）"
        case "realtime.rejected":
            let reason = object["reason"] as? String ?? ""
            lastRealtimeEvent = "实时被拒：\(reason)"
            if reason.lowercased().contains("unauth") {
                status = .signedOut
            }
        default:
            lastRealtimeEvent = "实时事件：\(kind)"
        }
    }

    private func apply(liveState: LiveState, pumpError: String) {
        switch liveState {
        case .online:
            status = .online
            if !realtimeStarted {
                Task { await startRealtime() }
            }
        case .offline:
            status = .offline(pumpError.isEmpty ? "无法连接服务端" : pumpError)
        case .signedOut:
            status = .signedOut
        }
    }

    private func apply(clientError failure: CoreFailure) {
        switch failure {
        case .unauthorized:
            status = .signedOut
        case .offline:
            status = .offline(failure.message)
        default:
            status = .offline(failure.message)
        }
    }
}
