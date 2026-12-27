import Foundation
import Security

// MARK: - Keychain 本地存储
//
// 存两类数据：
// 1. App 级非敏感偏好：服务端 base URL、设备标识 deviceId；
// 2. 登录会话凭证（access/refresh/expiresAtMs），由系统 Keychain 的
//    `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` 条目保护，不写
//    UserDefaults、不写 SQLite、不打印到日志。Rust 内核只持有进程内 token 槽，
//    冷启动时从这里读出并经 `WxlikeClient.setSessionCredentials` 注入。
//    这与 Android 壳的 AndroidKeyStore 加密落盘对等；两端都还没有把 Keychain /
//    Keystore 后端注入 Rust `Secrets` 端口（`SECRETS-OS-BACKED` 仍 open）。

public enum KeychainError: Error, Equatable {
    case unexpectedStatus(OSStatus)
    case invalidCredential(String)
}

public final class KeychainStore {
    public struct SessionCredential: Codable, Equatable {
        public let accessToken: String
        public let refreshToken: String?
        public let expiresAtMs: Int64?

        public init(accessToken: String, refreshToken: String?, expiresAtMs: Int64?) {
            self.accessToken = accessToken
            self.refreshToken = refreshToken
            self.expiresAtMs = expiresAtMs
        }
    }

    public static let shared = KeychainStore()

    private let service = "com.wxlike.mobile"
    private let deviceIdKey = "deviceId"
    private let baseURLKey = "serverBaseURL"
    private let sessionCredentialKey = "sessionCredential.v1"

    private init() {}

    public func set(_ value: String, forKey key: String) throws {
        try write(value, forKey: key, accessible: kSecAttrAccessibleAfterFirstUnlock)
    }

    private func write(_ value: String, forKey key: String, accessible: CFString) throws {
        let data = Data(value.utf8)
        let baseQuery: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key,
        ]
        SecItemDelete(baseQuery as CFDictionary)

        var attributes = baseQuery
        attributes[kSecValueData as String] = data
        attributes[kSecAttrAccessible as String] = accessible
        let status = SecItemAdd(attributes as CFDictionary, nil)
        guard status == errSecSuccess else {
            throw KeychainError.unexpectedStatus(status)
        }
    }

    public func get(_ key: String) -> String? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        guard status == errSecSuccess, let data = item as? Data else { return nil }
        return String(data: data, encoding: .utf8)
    }

    public func delete(_ key: String) {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key,
        ]
        SecItemDelete(query as CFDictionary)
    }

    // MARK: 登录会话凭证

    /// 加密保存登录会话凭证。只接受非空 access token；空 refresh/非法过期时间归一为 nil。
    /// 写入失败向上抛错，调用方必须向用户显示失败，不得假称已持久化。
    public func saveSession(
        accessToken: String,
        refreshToken: String?,
        expiresAtMs: Int64?
    ) throws {
        let access = accessToken.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !access.isEmpty, !access.contains("\r"), !access.contains("\n") else {
            throw KeychainError.invalidCredential("access token 为空或含换行，拒绝写入 Keychain")
        }
        let refresh = refreshToken?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
        if let refresh, refresh.contains("\r") || refresh.contains("\n") {
            throw KeychainError.invalidCredential("refresh token 含换行，拒绝写入 Keychain")
        }
        let expiry = (expiresAtMs ?? 0) > 0 ? expiresAtMs : nil
        let credential = SessionCredential(
            accessToken: access,
            refreshToken: refresh,
            expiresAtMs: expiry
        )
        let data: Data
        do {
            data = try JSONEncoder().encode(credential)
        } catch {
            throw KeychainError.invalidCredential("会话凭证序列化失败：\(error.localizedDescription)")
        }
        guard let encoded = String(data: data, encoding: .utf8) else {
            throw KeychainError.invalidCredential("会话凭证编码失败")
        }
        try write(
            encoded,
            forKey: sessionCredentialKey,
            accessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        )
    }

    /// 读取会话凭证。不存在或内容损坏（解码失败/access 为空）返回 nil；损坏条目会被清除，
    /// 不会把半条凭证当成已登录恢复。
    public func loadSession() -> SessionCredential? {
        guard let raw = get(sessionCredentialKey), !raw.isEmpty,
              let data = raw.data(using: .utf8) else {
            return nil
        }
        guard let credential = try? JSONDecoder().decode(SessionCredential.self, from: data),
              !credential.accessToken.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            delete(sessionCredentialKey)
            return nil
        }
        return credential
    }

    /// 退出登录：彻底删除会话凭证条目（调用方同时清内核内存 token）。
    public func clearSession() {
        delete(sessionCredentialKey)
    }

    /// 设备标识：首次访问生成 UUID 并持久化；登录请求的 device_id 用它。
    public var deviceId: String {
        if let existing = get(deviceIdKey), !existing.isEmpty { return existing }
        let generated = UUID().uuidString
        try? set(generated, forKey: deviceIdKey)
        return generated
    }

    public var serverBaseURL: String {
        get { get(baseURLKey) ?? "http://127.0.0.1:8099" }
        set { try? set(newValue, forKey: baseURLKey) }
    }
}

private extension String {
    var nilIfEmpty: String? {
        isEmpty ? nil : self
    }
}
