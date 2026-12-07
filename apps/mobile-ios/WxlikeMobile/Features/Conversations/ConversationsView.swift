import SwiftUI

/// 会话列表：分页窗口 / 下拉刷新 / 空态 / 错误重试。
struct ConversationsView: View {
    let client: WxlikeClientGateway
    @StateObject private var vm: ConversationsViewModel

    init(client: WxlikeClientGateway) {
        self.client = client
        _vm = StateObject(wrappedValue: ConversationsViewModel(client: client))
    }

    var body: some View {
        NavigationStack {
            Group {
                if vm.isLoading && vm.rows.isEmpty {
                    ProgressView("加载会话…")
                } else if let error = vm.errorMessage, vm.rows.isEmpty {
                    ErrorRetryView(message: error) { Task { await vm.refresh() } }
                } else if vm.rows.isEmpty {
                    EmptyStateView(
                        title: "暂无会话",
                        systemImage: "bubble.left.and.bubble.right",
                        message: "登录后若服务端暂无会话，这里会显示空态。"
                    )
                } else {
                    List {
                        ForEach(vm.visibleRows) { row in
                            NavigationLink {
                                ChatView(client: client, conv: row.conv, title: row.title)
                            } label: {
                                ConversationRowView(row: row)
                            }
                        }
                        if vm.hasMore {
                            Button("加载更多") { vm.loadMore() }
                                .font(.footnote)
                        }
                    }
                    .refreshable { await vm.refresh() }
                }
            }
            .navigationTitle("会话")
            .task { await vm.loadInitial() }
        }
    }
}

/// 会话行：标题 / 类型 / 成员 / 未读（-1 显示“未知”，不显示假 0）/ 本地待发。
struct ConversationRowView: View {
    let row: ConversationRow

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: row.kind == "group" ? "person.3.fill" : "person.fill")
                .foregroundStyle(.secondary)
                .frame(width: 34)
            VStack(alignment: .leading, spacing: 2) {
                Text(row.title.isEmpty ? row.conv : row.title)
                    .font(.subheadline.weight(.medium))
                    .lineLimit(1)
                Text("\(row.kind) · \(row.members) 人")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            VStack(alignment: .trailing, spacing: 2) {
                unreadBadge
                if row.pending > 0 {
                    Text("待发 \(row.pending)")
                        .font(.caption2)
                        .foregroundStyle(.orange)
                }
            }
        }
        .padding(.vertical, 4)
    }

    @ViewBuilder private var unreadBadge: some View {
        if row.unread < 0 {
            Text("未读未知").font(.caption2).foregroundStyle(.secondary)
        } else if row.unread > 0 {
            Text("\(row.unread)")
                .font(.caption2.bold())
                .padding(.horizontal, 7).padding(.vertical, 2)
                .background(Color.accentColor, in: Capsule())
                .foregroundStyle(.white)
        }
    }
}

/// 通用错误重试占位。
struct ErrorRetryView: View {
    let message: String
    let retry: () -> Void

    var body: some View {
        VStack(spacing: 12) {
            Image(systemName: "wifi.exclamationmark").font(.largeTitle).foregroundStyle(.orange)
            Text("加载失败").font(.headline)
            Text(message).font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
            Button("重试", action: retry).buttonStyle(.borderedProminent)
        }
        .padding()
    }
}
