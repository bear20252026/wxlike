import Foundation

// MARK: - WxlikeClient（UniFFI 类型化对象）的 Swift concurrency 包装
//
// 全 App 唯一的 Rust 内核与唯一 SQLite（`Application Support/wxlike-client/wxlike.db`）：
// 登录/会话/消息/媒体/outbox/群管理/实时事件全部走这个类型化对象，不再有 CoreHandle
// 第二内核或第二份数据库。

public final class WxlikeClientGateway: @unchecked Sendable {
    private let client: WxlikeClient

    private init(client: WxlikeClient) {
        self.client = client
    }

    /// 打开类型化客户端。dbPath 为 App 私有目录下的 SQLite 文件（Rust 侧 Outbox 与本地缓存）。
    public static func open(baseURL: String, dbPath: String) async throws -> WxlikeClientGateway {
        let client = try await runBlocking {
            try newWxlikeClientWithSecrets(
                base: baseURL,
                dbPath: dbPath,
                secretStore: KeychainSecretStore()
            )
        }
        return WxlikeClientGateway(client: client)
    }

    /// 冷启动从 Keychain（经 Rust `Secrets` 端口）恢复完整会话；无保存条目返回 false，
    /// 条目损坏/服务端不一致抛错（Rust 已删除坏条目）。
    public func restoreSessionFromSecrets() async throws -> Bool {
        let client = self.client
        return try await runBlocking { try client.restoreSession() }
    }

    /// 最近一次 Rust 侧 OS 密钥写入/删除失败原因（成功后自动清空）。
    public func sessionPersistenceError() -> String? {
        client.sessionPersistenceError()
    }

    /// 同步读取当前会话（无 token 时返回 signedIn=false 的 SessionInfo，不抛错）。
    public func session() -> SessionInfo {
        client.session()
    }

    // MARK: 会话凭据（只经内存槽进出 Rust 内核；持久化由 KeychainStore 负责）

    /// 当前内存中的 access token；未登录为 nil。不打印、不写入日志。
    public func sessionToken() -> String? {
        client.sessionToken()
    }

    /// 当前内存中的 refresh token；未签发为 nil。
    public func sessionRefreshToken() -> String? {
        client.sessionRefreshToken()
    }

    /// 登录首跳 access token 过期时间（毫秒时间戳）；未知为 nil。
    public func sessionExpiresAt() -> Int64? {
        client.sessionExpiresAt()
    }

    /// 冷启动从 Keychain 解密后一次性注入 access/refresh/expires 三个内存槽。
    public func setSessionCredentials(
        accessToken: String,
        refreshToken: String?,
        expiresAtMs: Int64?
    ) async throws {
        let client = self.client
        try await runBlocking {
            try client.setSessionCredentials(
                accessToken: accessToken,
                refreshToken: refreshToken,
                expiresAtMs: expiresAtMs
            )
        }
    }

    /// 旧 KeychainStore 兼容迁移：把当前内存会话立即写入注入的 Keychain `SecretStore`。
    /// 主路径登录/刷新/登出由 Rust 状态机自动持久化；仅旧条目回退恢复后调用一次。
    public func persistSessionNow() async throws {
        let client = self.client
        try await runBlocking { try client.persistSessionNow() }
    }

    /// 用内存中的 refresh_token 静默续期（单飞/轮换状态机在 Rust `refresh_session`）。
    /// 成功后通过 `sessionToken/sessionRefreshToken/sessionExpiresAt` 读回新凭证并覆盖 Keychain。
    public func refreshSession() async throws -> SessionRefreshResult {
        let client = self.client
        return try await runBlocking { try client.refreshSession() }
    }

    /// 清除内核内存 token（退出登录/续期被拒降级时调用）；不触碰 SQLite。
    public func clearToken() async throws {
        let client = self.client
        try await runBlocking { try client.clearToken() }
    }

    // MARK: 401 自动续期（与 Android SessionExecutor/SessionRequestRetry 对等）

    /// 业务调用统一入口：首次抛出 `WxlikeError.unauthorized` 时经 FFI `refresh_session()`
    /// 续期（单飞/轮换状态机在 Rust `client-core::refresh_kernel`），成功后把轮换后的
    /// access/refresh/expires 整体覆盖回 Keychain，并用新 token 重试原调用恰好一次。
    ///
    /// 失败语义与 Android 对齐：
    /// * 网络/5xx 瞬时失败（`retryable=true`）→ 抛 `Network` 临时不可用，**保留 Keychain 凭证、不登出**；
    /// * 服务端明确拒绝（`logout_required=true`）→ 清 Keychain 条目并原样抛 401；
    /// * 第二次仍 401 直接上抛，不循环刷新。
    private func runAuthorized<T>(_ work: @escaping @Sendable () throws -> T) async throws -> T {
        do {
            return try await runBlocking(work)
        } catch let error as WxlikeError {
            guard case .unauthorized(_) = error else { throw error }
            let result: SessionRefreshResult
            do {
                result = try await runBlocking { try self.client.refreshSession() }
            } catch {
                throw WxlikeError.network(detail: "会话续期暂时不可用：\(error.localizedDescription)")
            }
            if result.refreshed {
                if let persistenceError = persistCurrentCredentials() {
                    throw WxlikeError.unexpected(
                        detail: "会话已续期但未能写入 Keychain：\(persistenceError)"
                    )
                }
                return try await runBlocking(work)
            }
            if result.logoutRequired {
                KeychainStore.shared.clearSession()
                throw error
            }
            if result.retryable {
                let reason = result.error.isEmpty ? "请稍后重试" : result.error
                throw WxlikeError.network(detail: "会话续期暂时不可用：\(reason)")
            }
            throw error
        }
    }

    /// 自动续期成功后把 Rust 内存里的新凭证整体覆盖到 Keychain；返回失败原因（nil=成功）。
    private func persistCurrentCredentials() -> String? {
        guard let token = self.client.sessionToken(),
              !token.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return "核心未返回 access token"
        }
        do {
            try KeychainStore.shared.saveSession(
                accessToken: token,
                refreshToken: self.client.sessionRefreshToken(),
                expiresAtMs: self.client.sessionExpiresAt()
            )
            return nil
        } catch {
            return error.localizedDescription
        }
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

    /// 注册推送设备 token（APNs alert 用 `ios`，PushKit VoIP 用 `ios_voip`）。
    public func registerPushToken(platform: String = "ios", token: String) async throws {
        let client = self.client
        try await runAuthorized { try client.registerPushToken(platform: platform, token: token) }
    }

    public func logout() async throws {
        let client = self.client
        try await runBlocking { try client.logout() }
    }

    @discardableResult
    public func connect() async throws -> LiveInfo {
        let client = self.client
        return try await runAuthorized { try client.connect() }
    }

    public func disconnect() async {
        let client = self.client
        await runBlocking { client.disconnect() }
    }

    @discardableResult
    public func liveInfo() async throws -> LiveInfo {
        let client = self.client
        return try await runAuthorized { try client.liveInfo() }
    }

    // MARK: 会话 / 消息读

    @discardableResult
    public func conversations() async throws -> ConversationList {
        let client = self.client
        return try await runAuthorized { try client.conversations() }
    }

    @discardableResult
    public func history(conv: String, beforeSeq: Int64, limit: Int64) async throws -> MessagePage {
        let client = self.client
        return try await runAuthorized {
            try client.history(conv: conv, beforeSeq: beforeSeq, limit: limit)
        }
    }

    @discardableResult
    public func unread(conv: String) async throws -> UnreadState {
        let client = self.client
        return try await runAuthorized { try client.unread(conv: conv) }
    }

    @discardableResult
    public func markRead(conv: String, uptoSeq: Int64) async throws -> UnreadState {
        let client = self.client
        return try await runAuthorized { try client.markRead(conv: conv, uptoSeq: uptoSeq) }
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
        return try await runAuthorized { try client.sendText(conv: conv, text: text) }
    }

    @discardableResult
    public func sendImage(
        conv: String,
        mediaId: String,
        text: String,
        idempotencyKey: String
    ) async throws -> SendOutcome {
        let client = self.client
        return try await runAuthorized {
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
        return try await runAuthorized {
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
        return try await runAuthorized {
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
        return try await runAuthorized {
            try client.mediaUploadComplete(uploadId: uploadId, digest: digest)
        }
    }

    @discardableResult
    public func mediaUploadStatus(uploadId: String) async throws -> FfiMediaUploadStatus {
        let client = self.client
        return try await runAuthorized { try client.mediaUploadStatus(uploadId: uploadId) }
    }

    /// 读取媒体字节（thumb=true 取缩略图）。图片渲染只使用这里返回的真实 Data。
    @discardableResult
    public func mediaBlobGet(mediaId: String, thumb: Bool) async throws -> FfiMediaBlob {
        let client = self.client
        return try await runAuthorized { try client.mediaBlobGet(mediaId: mediaId, thumb: thumb) }
    }

    // MARK: Outbox（读 Rust 持久化状态；Swift 不自建队列）

    @discardableResult
    public func outboxStatus() async throws -> OutboxSummary {
        let client = self.client
        return try await runAuthorized { try client.outboxStatus() }
    }

    @discardableResult
    public func flushOutbox() async throws -> FlushReport {
        let client = self.client
        return try await runAuthorized { try client.flushOutbox() }
    }

    @discardableResult
    public func retryOutbox(taskId: String) async throws -> OutboxSummary {
        let client = self.client
        return try await runAuthorized { try client.retryOutbox(taskId: taskId) }
    }

    @discardableResult
    public func dropOutbox(taskId: String) async throws -> Bool {
        let client = self.client
        return try await runAuthorized { try client.dropOutbox(taskId: taskId) }
    }

    // MARK: 实时事件（WxlikeClient.start_realtime + subscribe_events，protocol v3）

    private var realtimeSink: WxlikeRealtimeSink?

    /// 注册 EventSink（Rust 专用分发线程回调）；回调线程不直接碰 UI。
    public func subscribeEvents(_ handler: @escaping @Sendable (String) -> Void) async throws {
        let client = self.client
        let sink = WxlikeRealtimeSink(onEvent: handler)
        try await runBlocking { try client.subscribeEvents(sink: sink) }
        self.realtimeSink = sink
    }

    /// 启动 WS 实时长连接（幂等；要求已登录，断线自动退避重连）。
    public func startRealtime() async throws {
        let client = self.client
        try await runAuthorized { try client.startRealtime() }
    }

    /// 停止实时长连接（幂等，不清凭据/缓存）。
    public func stopRealtime() async {
        let client = self.client
        await runBlocking { client.stopRealtime() }
    }

    /// 实时连接状态快照（不联网）。
    public func realtimeStatus() -> RealtimeInfo {
        client.realtimeStatus()
    }

    // MARK: 群管理（与 Android 共用同一组 WxlikeClient 类型化导出）

    @discardableResult
    public func groupCreate(
        name: String,
        memberIds: [String],
        idempotencyKey: String
    ) async throws -> FfiGroupCreated {
        let client = self.client
        return try await runAuthorized {
            try client.groupCreate(name: name, memberIds: memberIds, idempotencyKey: idempotencyKey)
        }
    }

    @discardableResult
    public func groupRename(groupId: String, name: String) async throws -> FfiGroupInfo {
        let client = self.client
        return try await runAuthorized { try client.groupRename(groupId: groupId, name: name) }
    }

    @discardableResult
    public func groupInfo(groupId: String) async throws -> FfiGroupInfo {
        let client = self.client
        return try await runAuthorized { try client.groupInfo(groupId: groupId) }
    }
}

/// 把同步阻塞的 UniFFI 调用放到 detached task，避免阻塞 actor 执行器/主线程。
func runBlocking<T>(_ work: @Sendable () throws -> T) async throws -> T {
    try await withCheckedThrowingContinuation { continuation in
        Task.detached {
            do {
                continuation.resume(returning: try work())
            } catch {
                continuation.resume(throwing: error)
            }
        }
    }
}

/// 实现生成的 `EventSink` 回调接口。Rust 在专用分发线程调用 onEvent，
/// 这里只做线程安全的闭包转发（闭包内 hop 回 MainActor）。
final class WxlikeRealtimeSink: NSObject, EventSink, @unchecked Sendable {
    private let onEvent: (String) -> Void

    init(onEvent: @escaping @Sendable (String) -> Void) {
        self.onEvent = onEvent
    }

    func onEvent(eventJson: String) {
        onEvent(eventJson)
    }
}
