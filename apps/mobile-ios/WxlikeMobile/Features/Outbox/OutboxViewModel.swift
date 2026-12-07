import Foundation
import SwiftUI

// MARK: - 发件箱 ViewModel
//
// 只读 WxlikeClient.outboxStatus() 的 Rust 持久化 outbox（重启后由 Rust 侧
// WxlikeClient::new 打开 Outbox 并由补发线程恢复）。Swift 不维护自己的发送队列，
// 只提供 刷新 / 立即补发 / 单条重试 / 删除 四个真实操作。

@MainActor
final class OutboxViewModel: ObservableObject {
    @Published var summary: OutboxSummary?
    @Published var isLoading = false
    @Published var errorMessage: String?

    private let client: WxlikeClientGateway

    init(client: WxlikeClientGateway) {
        self.client = client
    }

    func refresh() async {
        isLoading = true
        errorMessage = nil
        defer { isLoading = false }
        do {
            summary = try await client.outboxStatus()
        } catch let failure as CoreFailure {
            errorMessage = failure.message
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    func flush() async {
        do {
            _ = try await client.flushOutbox()
            await refresh()
        } catch let failure as CoreFailure {
            errorMessage = failure.message
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    func retry(taskId: String) async {
        do {
            _ = try await client.retryOutbox(taskId: taskId)
            await refresh()
        } catch let failure as CoreFailure {
            errorMessage = failure.message
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    func drop(taskId: String) async {
        do {
            _ = try await client.dropOutbox(taskId: taskId)
            await refresh()
        } catch let failure as CoreFailure {
            errorMessage = failure.message
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}
