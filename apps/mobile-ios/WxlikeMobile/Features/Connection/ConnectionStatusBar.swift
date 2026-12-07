import SwiftUI

/// 顶部连接状态条：颜色只反映真实状态（未知灰 / 在线绿 / 离线橙 / 未登录灰红 / 致命红）。
struct ConnectionStatusBar: View {
    @ObservedObject var store: ConnectionStore

    var body: some View {
        HStack(spacing: 8) {
            Circle()
                .fill(dotColor)
                .frame(width: 8, height: 8)
            Text(store.status.label)
                .font(.caption.weight(.semibold))
            if let info = store.liveInfo {
                Text("pending \(info.pending)")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            Button {
                Task { await store.reconnect() }
            } label: {
                if store.isProbing {
                    ProgressView().controlSize(.mini)
                } else {
                    Text("重连").font(.caption)
                }
            }
            .buttonStyle(.borderless)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(.ultraThinMaterial)
    }

    private var dotColor: Color {
        switch store.status {
        case .online: return .green
        case .offline: return .orange
        case .signedOut: return .gray
        case .unknown: return .gray
        case .coreFatal: return .red
        }
    }
}

/// 连接页：展示权威 liveInfo、CoreHandle 最近事件与手动重连。
struct ConnectionView: View {
    @EnvironmentObject private var app: AppState

    private var store: ConnectionStore { app.connection }

    var body: some View {
        NavigationStack {
            List {
                Section("业务连接（WxlikeClient.liveInfo）") {
                    row("状态", value: store.status.label)
                    if let info = store.liveInfo {
                        row("用户", value: info.userId.isEmpty ? "—" : info.userId)
                        row("服务端", value: info.server)
                        row("待发队列", value: "\(info.pending)")
                        if !info.pumpError.isEmpty {
                            row("补发错误", value: info.pumpError)
                        }
                    } else {
                        Text("尚未取得 liveInfo（点击下方“立即探测”）")
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                }
                Section("CoreHandle 事件通道（EventSink）") {
                    Text(store.lastCoreEvent)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                    Text("说明：CoreHandle 当前无 token 注入导出，JSON 通道鉴权动作可能返回 unauthorized；登录态与可达性以 WxlikeClient 为准。")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }
                Section {
                    Button("立即探测") { Task { await store.probe() } }
                    Button("重新连接并补发") { Task { await store.reconnect() } }
                    Button("退出登录", role: .destructive) {
                        Task { await app.signOut() }
                    }
                }
            }
            .navigationTitle("连接")
        }
        .task { await store.probe() }
    }

    private func row(_ key: String, value: String) -> some View {
        HStack {
            Text(key).foregroundStyle(.secondary)
            Spacer()
            Text(value).multilineTextAlignment(.trailing)
        }
    }
}
