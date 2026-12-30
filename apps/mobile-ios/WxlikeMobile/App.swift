import SwiftUI

@main
struct WxlikeMobileApp: App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @StateObject private var appState = AppState()

    var body: some Scene {
        WindowGroup {
            RootView()
                .environmentObject(appState)
        }
    }
}

/// 应用级状态：只打开一个 FFI 对象（`WxlikeClient`）和它唯一的 SQLite 文件。
///
/// 旧的 `CoreHandle`（`CoreGateway`）第二内核与 `Application Support/wxlike-core`
/// 已删除：鉴权、消息、媒体、outbox、群管理与实时事件全部走同一个 `WxlikeClient`，
/// 实时连接按 protocol v3 由 `startRealtime()` 启动并由 `EventSink` 推送。
///
/// 启动失败（锁占用、目录不可写等）直接展示真实错误并允许重试，不注入 mock 数据。
@MainActor
final class AppState: ObservableObject {
    enum BootstrapState: Equatable {
        case loading
        case ready
        case failed(String)
    }

    @Published var bootstrap: BootstrapState = .loading
    @Published var isSignedIn: Bool = false
    @Published var baseURL: String
    /// Keychain 会话读写失败的最后一条真实原因；nil 表示最近一次读写成功或未尝试。
    @Published var sessionPersistenceError: String?

    let connection: ConnectionStore

    private(set) var client: WxlikeClientGateway?
    private var probeTask: Task<Void, Never>?

    init() {
        let stored = KeychainStore.shared.serverBaseURL
        self.baseURL = stored
        self.connection = ConnectionStore()
    }

    /// 启动核心。可由 RootView.task 与错误页“重试”按钮重复调用。
    func bootstrap() async {
        bootstrap = .loading
        do {
            let fileManager = FileManager.default
            let appSupport = try fileManager.url(
                for: .applicationSupportDirectory,
                in: .userDomainMask,
                appropriateFor: nil,
                create: true
            )
            let clientDir = appSupport.appendingPathComponent("wxlike-client", isDirectory: true)
            try fileManager.createDirectory(at: clientDir, withIntermediateDirectories: true)

            // 单核：全 App 只打开这一份 WxlikeClient / 唯一的 wxlike.db。
            let client = try await WxlikeClientGateway.open(
                baseURL: baseURL,
                dbPath: clientDir.appendingPathComponent("wxlike.db").path
            )
            // 删除旧版 CoreHandle 第二内核遗留的 client.db/secrets.tsv（明文凭据），
            // 遗留数据从未被业务 UI 使用，WxlikeClient 的 wxlike.db 是唯一数据源。
            let legacyCoreDir = appSupport.appendingPathComponent("wxlike-core", isDirectory: true)
            if fileManager.fileExists(atPath: legacyCoreDir.path) {
                try? fileManager.removeItem(at: legacyCoreDir)
            }

            self.client = client
            await connection.attach(client: client)
            // 冷启动：优先经 Rust `Secrets` seam 从 Keychain 恢复完整会话（状态机自动校验/
            // 删除坏条目/持久化刷新轮换）；旧 KeychainStore 条目仅作兼容回退。失败如实显示，
            // 拿不到有效凭证就停在未登录态，不伪造已登录。
            await restoreSessionIfNeeded(client: client)
            isSignedIn = client.session().signedIn
            bootstrap = .ready
            if isSignedIn {
                PushCallManager.shared.attach(client: client)
                await connection.startRealtime()
            }
            connection.startPeriodicProbe()
        } catch {
            // 真实错误透传（WxlikeError 或文件系统错误），不吞错、不假装成功。
            bootstrap = .failed(error.localizedDescription)
        }
    }

    func refreshSession() {
        guard let client else { return }
        isSignedIn = client.session().signedIn
        if isSignedIn {
            // 登录/扫码/短信验证成功后的统一收口：Rust 状态机已把凭证写入注入的
            // Keychain `SecretStore`，这里读取其持久化结果并启动实时。
            syncSessionPersistenceError(client: client)
            PushCallManager.shared.attach(client: client)
            Task { await connection.startRealtime() }
        } else {
            KeychainStore.shared.clearSession()
            PushCallManager.shared.detach()
        }
    }

    func signOut() async {
        PushCallManager.shared.detach()
        await client?.stopRealtime()
        try? await client?.logout()
        // 退出登录：Keychain 密文、内核内存 token、本地消息/队列三者一起清。
        KeychainStore.shared.clearSession()
        sessionPersistenceError = nil
        isSignedIn = false
        connection.markSignedOut()
    }

    /// 读取 Rust 侧最近一次 OS 密钥持久化结果；失败不静默，供连接页展示。
    private func syncSessionPersistenceError(client: WxlikeClientGateway) {
        if let err = client.sessionPersistenceError() {
            sessionPersistenceError = "会话写入系统钥匙串失败：\(err)"
        } else {
            sessionPersistenceError = nil
        }
    }

    /// 冷启动恢复：Rust `Secrets` seam（Keychain）优先；没有条目时才回退旧 KeychainStore
    /// → FFI 三槽 →（过期时）FFI 续期。
    private func restoreSessionIfNeeded(client: WxlikeClientGateway) async {
        guard !client.session().signedIn else { return }
        do {
            if try await client.restoreSessionFromSecrets() {
                syncSessionPersistenceError(client: client)
                return
            }
        } catch {
            // Rust 已校验并删除损坏/服务端不一致条目；停在未登录态并展示真实原因。
            sessionPersistenceError = "恢复本地会话失败：\(error.localizedDescription)"
            return
        }
        guard let saved = KeychainStore.shared.loadSession() else { return }
        do {
            try await client.setSessionCredentials(
                accessToken: saved.accessToken,
                refreshToken: saved.refreshToken,
                expiresAtMs: saved.expiresAtMs
            )
        } catch {
            KeychainStore.shared.clearSession()
            sessionPersistenceError = "恢复本地会话失败，已清除 Keychain 条目：\(error.localizedDescription)"
            return
        }
        // 把旧 KeychainStore 条目迁入 Rust `Secrets` seam；迁移成功才清掉旧条目，
        // 之后冷启动直接走 `restoreSessionFromSecrets()`。
        do {
            try await client.persistSessionNow()
            KeychainStore.shared.clearSession()
        } catch {
            sessionPersistenceError = "会话迁移到系统钥匙串失败，保留旧条目：\(error.localizedDescription)"
        }
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        if let expires = saved.expiresAtMs, expires > 0, expires <= nowMs {
            do {
                let result = try await client.refreshSession()
                if result.refreshed {
                    syncSessionPersistenceError(client: client)
                } else if result.logoutRequired {
                    KeychainStore.shared.clearSession()
                    try? await client.clearToken()
                } else if !result.error.isEmpty {
                    sessionPersistenceError = result.retryable
                        ? "会话令牌已过期，续期暂时失败：\(result.error)"
                        : "会话续期失败：\(result.error)"
                }
            } catch {
                sessionPersistenceError = "会话续期失败：\(error.localizedDescription)"
            }
        }
    }
}
