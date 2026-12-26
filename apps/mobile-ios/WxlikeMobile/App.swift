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
            PushCallManager.shared.attach(client: client)
            Task { await connection.startRealtime() }
        } else {
            PushCallManager.shared.detach()
        }
    }

    func signOut() async {
        PushCallManager.shared.detach()
        await client?.stopRealtime()
        try? await client?.logout()
        isSignedIn = false
        connection.markSignedOut()
    }
}
