import SwiftUI

/// 发件箱：展示 Rust 持久化 outbox 条目，支持补发 / 重试 / 删除。
struct OutboxView: View {
    let client: WxlikeClientGateway
    @StateObject private var vm: OutboxViewModel

    init(client: WxlikeClientGateway) {
        self.client = client
        _vm = StateObject(wrappedValue: OutboxViewModel(client: client))
    }

    var body: some View {
        NavigationStack {
            Group {
                if vm.isLoading && vm.summary == nil {
                    ProgressView("加载发件箱…")
                } else if let error = vm.errorMessage, vm.summary == nil {
                    ErrorRetryView(message: error) { Task { await vm.refresh() } }
                } else if let summary = vm.summary, !summary.entries.isEmpty {
                    List {
                        Section {
                            HStack {
                                Label("待发 \(summary.pending)", systemImage: "clock")
                                Spacer()
                                Label("失败 \(summary.failed)", systemImage: "exclamationmark.triangle")
                                    .foregroundStyle(summary.failed > 0 ? .red : .secondary)
                            }
                            Button("立即补发全部") { Task { await vm.flush() } }
                        }
                        ForEach(summary.entries, id: \.taskId) { entry in
                            OutboxEntryRow(entry: entry, vm: vm)
                        }
                    }
                    .refreshable { await vm.refresh() }
                } else {
                    EmptyStateView(
                        title: "发件箱为空",
                        systemImage: "tray",
                        message: "待发送/失败的消息会由 Rust outbox 持久化在这里；重启 App 后自动恢复。"
                    )
                }
            }
            .navigationTitle("发件箱")
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("刷新") { Task { await vm.refresh() } }
                }
            }
            .task { await vm.refresh() }
        }
    }
}

private struct OutboxEntryRow: View {
    let entry: OutboxEntry
    let vm: OutboxViewModel

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                stateBadge(entry.state)
                Text(entry.kind).font(.caption2).foregroundStyle(.secondary)
                Spacer()
                Text(entry.conv).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
            }
            if !entry.text.isEmpty {
                Text(entry.text).font(.subheadline).lineLimit(3)
            }
            HStack(spacing: 12) {
                Text("尝试 \(entry.attempts)").font(.caption2).foregroundStyle(.secondary)
                if entry.nextRetryAt > 0 {
                    Text("下次重试 \(Self.format(ms: entry.nextRetryAt))")
                        .font(.caption2).foregroundStyle(.secondary)
                }
            }
            if !entry.lastError.isEmpty {
                Text(entry.lastError).font(.caption2).foregroundStyle(.red).lineLimit(3)
            }
            HStack {
                Button("重试") { Task { await vm.retry(taskId: entry.taskId) } }
                    .font(.caption)
                Button("删除", role: .destructive) { Task { await vm.drop(taskId: entry.taskId) } }
                    .font(.caption)
            }
        }
        .padding(.vertical, 4)
    }

    @ViewBuilder private func stateBadge(_ state: OutboxState) -> some View {
        switch state {
        case .pending:
            Text("待发/重试中").font(.caption2.bold()).foregroundStyle(.orange)
        case .sent:
            Text("已发送").font(.caption2.bold()).foregroundStyle(.green)
        case .failed:
            Text("失败").font(.caption2.bold()).foregroundStyle(.red)
        }
    }

    private static func format(ms: Int64) -> String {
        let date = Date(timeIntervalSince1970: TimeInterval(ms) / 1000.0)
        let formatter = DateFormatter()
        formatter.dateStyle = .short
        formatter.timeStyle = .short
        return formatter.string(from: date)
    }
}
