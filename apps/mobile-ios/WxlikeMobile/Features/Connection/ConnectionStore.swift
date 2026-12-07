import Foundation
import SwiftUI

// MARK: - 连接状态
//
// 两条真实信号合并，不造假绿：
// 1. CoreHandle EventSink → CoreGateway.events（result/error/fatal/overflow 帧）。
//    回调在 Rust 专用分发线程触发，CoreGateway 内部 hop 到 actor 后 yield 到
//    AsyncStream；本 Store 在 @MainActor 消费流并更新 UI 状态（不在回调线程改 UI）。
// 2. WxlikeClient.liveInfo() 周期性探测：其 LiveState（signedOut/offline/online）
//    来自带 token 的业务客户端，是登录/可达性的权威来源。
//
// 已知缺口（contracts/mobile/ffi-binding.md §7.2）：CoreHandle 当前无 token 注入，
// 其 JSON 通道上的鉴权动作会返回 unauthorized 帧；因此状态条以 liveInfo 为主，
// CoreHandle 事件仅作为“JSON 通道最近一帧”的诊断展示。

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
    @Published var lastCoreEvent: String = "尚未收到 CoreHandle 事件"
    @Published var liveInfo: LiveInfo?
    @Published var isProbing = false

    private weak var core: CoreGateway?
    private weak var client: WxlikeClientGateway?
    private var eventTask: Task<Void, Never>?
    private var probeTask: Task<Void, Never>?

    func attach(core: CoreGateway, client: WxlikeClientGateway) {
        self.core = core
        self.client = client
        eventTask = Task { [weak self] in
            let stream = await core.events
            for await event in stream {
                await self?.handle(event)
            }
        }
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

        // 1) 业务客户端权威状态（带 token）。
        if let client {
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

        // 2) CoreHandle JSON 通道探测（无 token，可能 unauthorized；这是真实帧，不吞）。
        if let core {
            do {
                let frame = try await core.send(CoreActionRequestBuilder.meInfo(), timeoutNanoseconds: 8_000_000_000)
                lastCoreEvent = "core result \(frame.actionId ?? "me.info") · status=\(frame.status ?? "?")"
            } catch let failure as CoreFailure {
                switch failure {
                case .unauthorized(let detail):
                    lastCoreEvent = "core 通道未鉴权（CoreHandle 暂无 token 注入）：\(detail)"
                case .offline(let detail):
                    lastCoreEvent = "core 通道离线：\(detail)"
                default:
                    lastCoreEvent = "core 通道错误：\(failure.message)"
                }
            } catch {
                lastCoreEvent = "core 通道错误：\(error.localizedDescription)"
            }
        }
    }

    func reconnect() async {
        // WxlikeClient.connect() 会校验 token 并触发 outbox 补发；失败如实展示。
        if let client {
            do {
                let info = try await client.connect()
                liveInfo = info
                apply(liveState: info.state, pumpError: info.pumpError)
            } catch {
                status = .offline(error.localizedDescription)
            }
        }
        await probe()
    }

    // MARK: - 事件流（@MainActor 消费）

    private func handle(_ event: CoreEvent) {
        switch event {
        case .result(let frame):
            lastCoreEvent = "core result \(frame.actionId ?? "?") · status=\(frame.status ?? "?")"
        case .error(let frame):
            lastCoreEvent = "core error \(frame.error.code): \(frame.error.message)"
        case .fatal(let message):
            status = .coreFatal(message)
            lastCoreEvent = "core fatal: \(message)"
        case .overflow(let dropped):
            lastCoreEvent = "core 事件队列溢出，丢弃 \(dropped) 条（需重同步）"
        case .unparsed(let raw):
            lastCoreEvent = "core 未解析事件：\(String(raw.prefix(100)))"
        }
    }

    private func apply(liveState: LiveState, pumpError: String) {
        switch liveState {
        case .online:
            status = .online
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
