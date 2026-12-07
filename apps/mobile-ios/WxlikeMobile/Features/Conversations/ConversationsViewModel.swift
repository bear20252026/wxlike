import Foundation
import SwiftUI

// MARK: - 会话列表 ViewModel
//
// 主链路走 WxlikeClient.conversations()（contracts/mobile/ffi-binding.md §6 推荐），
// 返回类型化 ConversationList { conversations: [ConversationRow], fromCache }。
// 服务端复合动作 conv.list 未提供游标，故“分页”为对返回数组的窗口化加载更多；
// 刷新 = 重新拉取。空态 / 错误重试均为真实状态，不塞 mock。

@MainActor
final class ConversationsViewModel: ObservableObject {
    @Published var rows: [ConversationRow] = []
    @Published var isLoading = false
    @Published var isRefreshing = false
    @Published var errorMessage: String?
    @Published var visibleCount = 20

    let pageSize = 20
    private let client: WxlikeClientGateway

    init(client: WxlikeClientGateway) {
        self.client = client
    }

    var visibleRows: [ConversationRow] {
        Array(rows.prefix(visibleCount))
    }

    var hasMore: Bool {
        visibleCount < rows.count
    }

    func loadInitial() async {
        guard rows.isEmpty else { return }
        await fetch(isRefresh: false)
    }

    func refresh() async {
        await fetch(isRefresh: true)
    }

    func loadMore() {
        guard hasMore else { return }
        visibleCount += pageSize
    }

    private func fetch(isRefresh: Bool) async {
        if isRefresh {
            isRefreshing = true
        } else {
            isLoading = true
        }
        errorMessage = nil
        defer {
            isLoading = false
            isRefreshing = false
        }
        do {
            let list = try await client.conversations()
            rows = list.conversations
            visibleCount = pageSize
        } catch let failure as CoreFailure {
            errorMessage = failure.message
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}

extension ConversationRow: Identifiable {
    public var id: String { conv }
}

// 注：ConversationsView 由 MainTabView 显式注入 WxlikeClientGateway，
// 不在 ViewModel 内做占位初始化。
