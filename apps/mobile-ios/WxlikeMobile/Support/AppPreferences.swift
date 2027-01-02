import Foundation

/// 壳侧非敏感偏好（服务端地址、设备标识），与会话凭证存储严格分开。
///
/// 会话凭证只经 Rust `Secrets` seam → [KeychainSecretStore] 读写；本类不存放任何
/// access/refresh token，也不经系统 Keychain 落盘。
final class AppPreferences {
    static let shared = AppPreferences()

    private let defaults = UserDefaults.standard
    private let deviceIdKey = "deviceId"
    private let baseURLKey = "serverBaseURL"

    private init() {}

    /// 设备标识：首次访问生成 UUID 并持久化；登录短信/扫码链路入参用它。
    var deviceId: String {
        if let existing = defaults.string(forKey: deviceIdKey), !existing.isEmpty {
            return existing
        }
        let generated = UUID().uuidString
        defaults.set(generated, forKey: deviceIdKey)
        return generated
    }

    /// 服务端根地址；未配置时回退到本机开发默认值。
    var serverBaseURL: String {
        get { defaults.string(forKey: baseURLKey) ?? "http://127.0.0.1:8099" }
        set { defaults.set(newValue, forKey: baseURLKey) }
    }
}
