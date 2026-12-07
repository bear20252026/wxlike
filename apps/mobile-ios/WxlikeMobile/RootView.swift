import SwiftUI

/// 根视图：按启动状态与登录态切换 启动/错误/登录/主界面。
struct RootView: View {
    @EnvironmentObject private var app: AppState

    var body: some View {
        Group {
            switch app.bootstrap {
            case .loading:
                VStack(spacing: 12) {
                    ProgressView()
                    Text("正在启动 Wxlike 核心…")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            case .failed(let message):
                BootstrapErrorView(message: message) {
                    Task { await app.bootstrap() }
                }
            case .ready:
                if app.isSignedIn {
                    MainTabView()
                } else if let client = app.client {
                    AuthView(client: client, onSignedIn: { app.refreshSession() })
                } else {
                    BootstrapErrorView(message: "WxlikeClient 未初始化，请重试。") {
                        Task { await app.bootstrap() }
                    }
                }
            }
        }
        .task {
            if app.bootstrap == .loading {
                await app.bootstrap()
            }
        }
    }
}

/// 启动失败页：展示真实错误 + 重试（不提供 mock 入口）。
struct BootstrapErrorView: View {
    let message: String
    let retry: () -> Void

    var body: some View {
        VStack(spacing: 16) {
            Image(systemName: "exclamationmark.triangle")
                .font(.largeTitle)
                .foregroundStyle(.orange)
            Text("核心启动失败")
                .font(.headline)
            Text(message)
                .font(.footnote)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .padding(.horizontal)
            Button("重试", action: retry)
                .buttonStyle(.borderedProminent)
        }
        .padding()
    }
}

/// 登录后的主界面：会话 / 发件箱 / 连接与账号。
struct MainTabView: View {
    @EnvironmentObject private var app: AppState

    var body: some View {
        if let client = app.client {
            TabView {
                ConversationsView(client: client)
                    .tabItem { Label("会话", systemImage: "bubble.left.and.bubble.right") }

                OutboxView(client: client)
                    .tabItem { Label("发件箱", systemImage: "tray.full") }

                ConnectionView()
                    .tabItem { Label("连接", systemImage: "antenna.radiowaves.left.and.right") }
            }
            .overlay(alignment: .top) {
                ConnectionStatusBar(store: app.connection)
            }
        } else {
            ProgressView("正在初始化业务客户端…")
        }
    }
}
