import Foundation
import SwiftUI

// MARK: - 聊天 ViewModel
//
// 主链路（contracts/mobile/ffi-binding.md §6）：
// - 历史：WxlikeClient.history(conv, beforeSeq, limit) -> MessagePage（类型化，含 nextBeforeSeq）
// - 文本：WxlikeClient.sendText -> SendOutcome（状态由 Rust outbox 维护）
// - 图片：PhotosPicker 取字节 -> SHA-256 -> mediaUploadBegin/Part/Complete ->
//   sendImage(mediaId)；分片字节走 WxlikeClient.mediaUploadPart（CoreHandle router
//   未登记 media.upload.part，故不能经 CoreGateway.dispatch 发送）
// - 重试：WxlikeClient.retryOutbox(taskId)；媒体渲染：mediaBlobGet 真实字节
// - 已读：markRead(conv, uptoSeq)
// 不构造假消息：发送行只在真实 FFI 返回 SendOutcome 后追加。

@MainActor
final class ChatViewModel: ObservableObject {
    enum SendState: Equatable {
        case sending
        case sent
        case failed(String)
    }

    struct Message: Identifiable, Equatable {
        let id: String
        let seq: Int64
        let msgId: String
        let sender: String
        let text: String
        let mediaId: String
        let kind: String
        let sentAtMs: Int64
        let mine: Bool
        var state: SendState
        var taskId: String?
        var error: String?
    }

    @Published var messages: [Message] = []
    @Published var isLoadingHistory = false
    @Published var historyError: String?
    @Published var isLoadingMore = false
    @Published var hasMore = false
    @Published var isSending = false
    @Published var sendError: String?
    @Published var uploadProgress: Double?
    @Published var uploadStatusText: String?

    let conv: String
    let title: String
    private let client: WxlikeClientGateway
    private var nextBeforeSeq: Int64 = 0
    private var mediaCache = NSCache<NSString, NSData>()

    init(client: WxlikeClientGateway, conv: String, title: String) {
        self.client = client
        self.conv = conv
        self.title = title
    }

    // MARK: 历史分页

    func loadInitial() async {
        isLoadingHistory = true
        historyError = nil
        defer { isLoadingHistory = false }
        do {
            let page = try await client.history(conv: conv, beforeSeq: 0, limit: 50)
            messages = page.messages.map { Self.makeMessage($0) }.sorted { $0.seq < $1.seq }
            nextBeforeSeq = page.nextBeforeSeq
            hasMore = page.nextBeforeSeq > 0
            await markRead()
        } catch let failure as CoreFailure {
            historyError = failure.message
        } catch {
            historyError = error.localizedDescription
        }
    }

    func loadOlder() async {
        guard hasMore, !isLoadingMore, nextBeforeSeq > 0 else { return }
        isLoadingMore = true
        defer { isLoadingMore = false }
        do {
            let page = try await client.history(conv: conv, beforeSeq: nextBeforeSeq, limit: 50)
            let older = page.messages.map { Self.makeMessage($0) }.sorted { $0.seq < $1.seq }
            let existing = Set(messages.map(\.id))
            let merged = older.filter { !existing.contains($0.id) } + messages
            messages = merged.sorted { $0.seq < $1.seq }
            nextBeforeSeq = page.nextBeforeSeq
            hasMore = page.nextBeforeSeq > 0
        } catch {
            historyError = error.localizedDescription
        }
    }

    // MARK: 文本发送

    func sendText(_ raw: String) async {
        let text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !isSending else { return }
        isSending = true
        sendError = nil
        defer { isSending = false }
        do {
            let outcome = try await client.sendText(conv: conv, text: text)
            appendOutcome(outcome, fallbackText: text, mediaId: "", kind: "text")
            await loadInitial()
        } catch let failure as CoreFailure {
            sendError = failure.message
        } catch {
            sendError = error.localizedDescription
        }
    }

    // MARK: 图片发送（真实字节 + SHA-256 + 分片 + media_id）

    func sendImage(_ picked: PickedImage) async {
        guard !isSending else { return }
        isSending = true
        sendError = nil
        uploadProgress = 0
        defer {
            isSending = false
            uploadProgress = nil
            uploadStatusText = nil
        }
        do {
            let digest = Hash.sha256Hex(picked.data)
            uploadStatusText = "建立上传会话"
            let session = try await client.mediaUploadBegin(
                purpose: "attachment",
                name: picked.fileName,
                size: Int64(picked.data.count),
                mime: picked.mime,
                digest: digest
            )

            let chunkSize = max(1, Int(session.partSize))
            var offset = 0
            while offset < picked.data.count {
                let end = min(offset + chunkSize, picked.data.count)
                let chunk = picked.data[offset..<end]
                let chunkDigest = Hash.sha256Hex(chunk)
                uploadStatusText = "上传分片 \(offset)/\(picked.data.count)"
                _ = try await client.mediaUploadPart(
                    uploadId: session.uploadId,
                    offset: Int64(offset),
                    bytes: chunk,
                    digest: chunkDigest
                )
                offset = end
                uploadProgress = Double(offset) / Double(max(1, picked.data.count))
            }

            uploadStatusText = "完成上传"
            let completed = try await client.mediaUploadComplete(uploadId: session.uploadId, digest: digest)
            guard !completed.mediaId.isEmpty else {
                throw CoreFailure.unexpected("media.upload.complete 未返回 media_id，不伪造发送")
            }

            uploadStatusText = "发送图片消息"
            let outcome = try await client.sendImage(
                conv: conv,
                mediaId: completed.mediaId,
                text: "",
                idempotencyKey: UUID().uuidString
            )
            appendOutcome(outcome, fallbackText: picked.fileName, mediaId: completed.mediaId, kind: "image")
            await loadInitial()
        } catch let failure as CoreFailure {
            sendError = failure.message
        } catch {
            sendError = error.localizedDescription
        }
    }

    // MARK: 重试 / 已读 / 媒体字节

    func retry(taskId: String) async {
        sendError = nil
        if let index = messages.firstIndex(where: { $0.taskId == taskId }) {
            messages[index].state = .sending
        }
        do {
            _ = try await client.retryOutbox(taskId: taskId)
            await loadInitial()
        } catch let failure as CoreFailure {
            sendError = failure.message
            if let index = messages.firstIndex(where: { $0.taskId == taskId }) {
                messages[index].state = .failed(failure.message)
            }
        } catch {
            sendError = error.localizedDescription
        }
    }

    func markRead() async {
        let upto = messages.last?.seq ?? 0
        guard upto > 0 else { return }
        _ = try? await client.markRead(conv: conv, uptoSeq: upto)
    }

    /// 读取媒体真实字节（thumb），内存缓存；失败返回 nil（视图显示失败，不占位假图）。
    func loadMedia(mediaId: String) async -> Data? {
        if let cached = mediaCache.object(forKey: mediaId as NSString) as Data? {
            return cached
        }
        do {
            let blob = try await client.mediaBlobGet(mediaId: mediaId, thumb: true)
            mediaCache.setObject(blob.bytes as NSData, forKey: mediaId as NSString)
            return blob.bytes
        } catch {
            return nil
        }
    }

    // MARK: - 映射

    private func appendOutcome(_ outcome: SendOutcome, fallbackText: String, mediaId: String, kind: String) {
        let state: SendState
        switch outcome.state {
        case .pending: state = .sending
        case .sent: state = .sent
        case .failed: state = .failed(outcome.error.isEmpty ? "发送失败" : outcome.error)
        }
        let message = Message(
            id: outcome.msgId.isEmpty ? (outcome.taskId.isEmpty ? UUID().uuidString : outcome.taskId) : outcome.msgId,
            seq: 0,
            msgId: outcome.msgId,
            sender: "me",
            text: fallbackText,
            mediaId: mediaId,
            kind: kind,
            sentAtMs: Int64(Date().timeIntervalSince1970 * 1000),
            mine: true,
            state: state,
            taskId: outcome.taskId.isEmpty ? nil : outcome.taskId,
            error: outcome.error.isEmpty ? nil : outcome.error
        )
        messages.append(message)
    }

    private static func makeMessage(_ chat: ChatMessage) -> Message {
        let id = chat.msgId.isEmpty ? "\(chat.conv)-\(chat.seq)" : chat.msgId
        return Message(
            id: id,
            seq: chat.seq,
            msgId: chat.msgId,
            sender: chat.sender,
            text: chat.text,
            mediaId: chat.mediaId,
            kind: chat.kind,
            sentAtMs: chat.sentAtMs,
            mine: chat.mine,
            state: .sent,
            taskId: nil,
            error: nil
        )
    }
}
