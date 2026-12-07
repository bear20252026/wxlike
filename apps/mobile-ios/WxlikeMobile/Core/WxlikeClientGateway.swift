import Foundation

// MARK: - WxlikeClient（UniFFI 类型化对象）的 Swift concurrency 包装
//
// 同一生成模块 wxlike_ffi 里除 CoreHandle 外还导出了 WxlikeClient
// （crates/ffi/src/client/mod.rs，#[uniffi::export]）。它覆盖 CoreHandle JSON
// 通道当前未导出的能力：
//   - 短信验证码登录：identityLoginChallenge / Verify / Resend
//   - 二维码登录（发起端）：qrLoginCreate / Bind / Poll / Exchange
//   - 二进制分片上传：mediaUploadBegin / Part / Complete / Status
//   - 媒体字节读取：mediaBlobGet（图片渲染走真实字节，不占位）
//   - 文本/图片发送与持久化 outbox：sendText / sendImage / outboxStatus /
//     flushOutbox / retryOutbox / dropOutbox
//   - 连接状态：connect / liveInfo / disconnect / session / logout
//
// 重要架构事实（务必在 README/NOT_BUILT 中保留）：
// CoreHandle 走 client-core 的 NativeCore/Session（JSON dispatch + EventSink），
// WxlikeClient 走 crates/client 的 executor + 自带 Outbox/Cache；二者是同一
// 生成模块里的两套本地栈。本壳按“各取其真实已导出能力”组合使用，不伪造统一
// 抽象。收敛为单一 CoreHandle 需要在 crates/ffi 新增导出（见汇报“待补 FFI”），
// 本轮按约束不修改 crates/**。

public final class WxlikeClientGateway: @unchecked Sendable {
    private let client: WxlikeClient

    private init(client: WxlikeClient) {
        self.client = client
    }

    /// 打开类型化客户端。dbPath 为 App 私有目录下的 SQLite 文件（Rust 侧 Outbox/Cache）。
    public static func open(baseURL: String, dbPath: String) async throws -> WxlikeClientGateway {
        let client = try await runBlocking {
            try WxlikeClient(base: baseURL, dbPath: dbPath)
        }
        return WxlikeClientGateway(client: client)
    }

    /// 同步读取当前会话（无 token 时返回 signedIn=false 的 SessionInfo，不抛错）。
    public func session() -> SessionInfo {
        client.session()
    }

    // MARK: 账号 / 连接

    @discardableResult
    public func login(name: String, password: String) async throws -> SessionInfo {
        let client = self.client
        return try await runBlocking { try client.login(name: name, password: password) }
    }

    @discardableResult
    public func register(name: String, password: String) async throws -> SessionInfo {
        let client = self.client
        return try await runBlocking { try client.register(name: name, password: password) }
    }

    public func logout() async throws {
        let client = self.client
        try await runBlocking { try client.logout() }
    }

    @discardableResult
    public func connect() async throws -> LiveInfo {
        let client = self.client
        return try await runBlocking { try client.connect() }
    }

    public func disconnect() async {
        let client = self.client
        await runBlocking { client.disconnect() }
    }

    @discardableResult
    public func liveInfo() async throws -> LiveInfo {
        let client = self.client
        return try await runBlocking { try client.liveInfo() }
    }

    // MARK: 会话 / 消息读

    @discardableResult
    public func conversations() async throws -> ConversationList {
        let client = self.client
        return try await runBlocking { try client.conversations() }
    }

    @discardableResult
    public func history(conv: String, beforeSeq: Int64, limit: Int64) async throws -> MessagePage {
        let client = self.client
        return try await runBlocking {
            try client.history(conv: conv, beforeSeq: beforeSeq, limit: limit)
        }
    }

    @discardableResult
    public func unread(conv: String) async throws -> UnreadState {
        let client = self.client
        return try await runBlocking { try client.unread(conv: conv) }
    }

    @discardableResult
    public func markRead(conv: String, uptoSeq: Int64) async throws -> UnreadState {
        let client = self.client
        return try await runBlocking { try client.markRead(conv: conv, uptoSeq: uptoSeq) }
    }

    // MARK: 短信验证码登录

    @discardableResult
    public func smsChallenge(
        phone: String,
        purpose: String = "login",
        deviceId: String,
        defaultCc: String = "+86"
    ) async throws -> FfiSmsChallenge {
        let client = self.client
        return try await runBlocking {
            try client.identityLoginChallenge(
                phone: phone,
                purpose: purpose,
                deviceId: deviceId,
                defaultCc: defaultCc
            )
        }
    }

    @discardableResult
    public func smsResend(
        challengeId: String,
        phone: String,
        purpose: String = "login",
        deviceId: String,
        defaultCc: String = "+86"
    ) async throws -> FfiSmsChallenge {
        let client = self.client
        return try await runBlocking {
            try client.identityLoginResend(
                challengeId: challengeId,
                phone: phone,
                purpose: purpose,
                deviceId: deviceId,
                defaultCc: defaultCc
            )
        }
    }

    @discardableResult
    public func smsVerify(
        challengeId: String,
        code: String,
        consentsJson: String = "[]",
        idempotencyKey: String
    ) async throws -> SessionInfo {
        let client = self.client
        return try await runBlocking {
            try client.identityLoginVerify(
                challengeId: challengeId,
                code: code,
                consentsJson: consentsJson,
                idempotencyKey: idempotencyKey
            )
        }
    }

    // MARK: 二维码登录（发起端：create -> bind -> poll -> exchange）

    @discardableResult
    public func qrCreate(deviceId: String, platform: String = "ios", label: String) async throws -> FfiQrTicket {
        let client = self.client
        return try await runBlocking {
            try client.qrLoginCreate(deviceId: deviceId, platform: platform, label: label)
        }
    }

    @discardableResult
    public func qrBind(
        qrId: String,
        secret: String,
        verifier: String,
        deviceId: String,
        platform: String = "ios",
        label: String
    ) async throws -> FfiQrDecision {
        let client = self.client
        return try await runBlocking {
            try client.qrLoginBind(
                qrId: qrId,
                secret: secret,
                verifier: verifier,
                deviceId: deviceId,
                platform: platform,
                label: label
            )
        }
    }

    @discardableResult
    public func qrPoll(qrId: String, verifier: String) async throws -> FfiQrPoll {
        let client = self.client
        return try await runBlocking { try client.qrLoginPoll(qrId: qrId, verifier: verifier) }
    }

    @discardableResult
    public func qrExchange(
        qrId: String,
        verifier: String,
        deviceId: String,
        platform: String = "ios",
        userAgent: String
    ) async throws -> FfiQrExchangeResult {
        let client = self.client
        return try await runBlocking {
            try client.qrLoginExchange(
                qrId: qrId,
                verifier: verifier,
                deviceId: deviceId,
                platform: platform,
                userAgent: userAgent
            )
        }
    }

    // 批准端（手机作为扫码批准方）：MVP 未接 UI，仅保留真实 FFI 包装，避免臆造。
    @discardableResult
    public func qrScan(secret: String) async throws -> FfiQrScanResult {
        let client = self.client
        return try await runBlocking { try client.qrLoginScan(secret: secret) }
    }

    @discardableResult
    public func qrApprove(qrId: String) async throws -> FfiQrDecision {
        let client = self.client
        return try await runBlocking { try client.qrLoginApprove(qrId: qrId) }
    }

    @discardableResult
    public func qrReject(qrId: String) async throws -> FfiQrDecision {
        let client = self.client
        return try await runBlocking { try client.qrLoginReject(qrId: qrId) }
    }

    // MARK: 消息发送（持久化 outbox，状态由 Rust 维护）

    @discardableResult
    public func sendText(conv: String, text: String) async throws -> SendOutcome {
        let client = self.client
        return try await runBlocking { try client.sendText(conv: conv, text: text) }
    }

    @discardableResult
    public func sendImage(
        conv: String,
        mediaId: String,
        text: String,
        idempotencyKey: String
    ) async throws -> SendOutcome {
        let client = self.client
        return try await runBlocking {
            try client.sendImage(
                conv: conv,
                mediaId: mediaId,
                text: text,
                idempotencyKey: idempotencyKey
            )
        }
    }

    // MARK: 媒体上传（真实字节链路）

    @discardableResult
    public func mediaUploadBegin(
        purpose: String,
        name: String,
        size: Int64,
        mime: String,
        digest: String
    ) async throws -> FfiMediaUploadSession {
        let client = self.client
        return try await runBlocking {
            try client.mediaUploadBegin(
                purpose: purpose,
                name: name,
                size: size,
                mime: mime,
                digest: digest
            )
        }
    }

    @discardableResult
    public func mediaUploadPart(
        uploadId: String,
        offset: Int64,
        bytes: Data,
        digest: String
    ) async throws -> FfiUploadPartAck {
        let client = self.client
        return try await runBlocking {
            try client.mediaUploadPart(
                uploadId: uploadId,
                offset: offset,
                bytes: bytes,
                digest: digest
            )
        }
    }

    @discardableResult
    public func mediaUploadComplete(uploadId: String, digest: String) async throws -> FfiMediaUploadResult {
        let client = self.client
        return try await runBlocking {
            try client.mediaUploadComplete(uploadId: uploadId, digest: digest)
        }
    }

    @discardableResult
    public func mediaUploadStatus(uploadId: String) async throws -> FfiMediaUploadStatus {
        let client = self.client
        return try await runBlocking { try client.mediaUploadStatus(uploadId: uploadId) }
    }

    /// 读取媒体字节（thumb=true 取缩略图）。图片渲染只使用这里返回的真实 Data。
    @discardableResult
    public func mediaBlobGet(mediaId: String, thumb: Bool) async throws -> FfiMediaBlob {
        let client = self.client
        return try await runBlocking { try client.mediaBlobGet(mediaId: mediaId, thumb: thumb) }
    }

    // MARK: Outbox（读 Rust 持久化状态；Swift 不自建队列）

    @discardableResult
    public func outboxStatus() async throws -> OutboxSummary {
        let client = self.client
        return try await runBlocking { try client.outboxStatus() }
    }

    @discardableResult
    public func flushOutbox() async throws -> FlushReport {
        let client = self.client
        return try await runBlocking { try client.flushOutbox() }
    }

    @discardableResult
    public func retryOutbox(taskId: String) async throws -> OutboxSummary {
        let client = self.client
        return try await runBlocking { try client.retryOutbox(taskId: taskId) }
    }

    @discardableResult
    public func dropOutbox(taskId: String) async throws -> Bool {
        let client = self.client
        return try await runBlocking { try client.dropOutbox(taskId: taskId) }
    }
}
