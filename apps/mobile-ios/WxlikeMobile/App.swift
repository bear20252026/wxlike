import SwiftUI

@main
struct WxlikeMobileApp: App {
    @StateObject private var appState = AppState()

    var body: some Scene {
        WindowGroup {
            RootView()
                .environmentObject(appState)
        }
    }
}

/// 应用级状态：启动两个 FFI 对象并持有连接状态。
///
/// 分层（见 contracts/mobile/ffi-binding.md §6 与 contracts/mobile/core-config.md §5）：
/// - `CoreGateway`（CoreHandle）：JSON dispatch + EventSink 事件 + 生命周期。
///   `CoreHandle.open` 只读 base_url/data_dir，**不接受 token**，当前也没有
///   token 注入导出（ffi-binding.md §7 缺口 2）；它的 data_dir 是目录形态
///   （client.db / client.lock / secrets.tsv），放 Application Support/wxlike-core。
/// - `WxlikeClientGateway`（WxlikeClient）：短信/QR 登录、会话/消息、媒体、outbox、
///   liveInfo。dbPath 是独立单文件，放 Application Support/wxlike-client/wxlike.db，
///   **不得**与 CoreHandle 的 data_dir 指向同一文件/目录。
///
/// 启动失败（无 core、锁占用、目录不可写等）直接展示真实错误并允许重试，
/// 不注入任何 mock 数据、不伪造登录态。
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

    private(set) var core: CoreGateway?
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
            let coreDir = appSupport.appendingPathComponent("wxlike-core", isDirectory: true)
            let clientDir = appSupport.appendingPathComponent("wxlike-client", isDirectory: true)
            try fileManager.createDirectory(at: coreDir, withIntermediateDirectories: true)
            try fileManager.createDirectory(at: clientDir, withIntermediateDirectories: true)

            // 1) CoreHandle：事件/JSON 通道（无 token）。
            let core = try await CoreGateway.open(
                config: CoreConfig(baseURL: baseURL, dataDir: coreDir.path)
            )
            try await core.startSubscribing()

            // 2) WxlikeClient：鉴权与业务（独立 SQLite 文件）。
            let client = try await WxlikeClientGateway.open(
                baseURL: baseURL,
                dbPath: clientDir.appendingPathComponent("wxlike.db").path
            )

            self.core = core
            self.client = client
            connection.attach(core: core, client: client)
            isSignedIn = client.session().signedIn
            bootstrap = .ready
            connection.startPeriodicProbe()
        } catch {
            // 真实错误透传（WxlikeError 或文件系统错误），不吞错、不假装成功。
            bootstrap = .failed(error.localizedDescription)
        }
    }

    func refreshSession() {
        guard let client else { return }
        isSignedIn = client.session().signedIn
    }

    func signOut() async {
        try? await client?.logout()
        isSignedIn = false
    }
}
