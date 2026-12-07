import Foundation
import Security

// MARK: - Keychain 本地偏好存储
//
// 只存 App 级非敏感偏好：服务端 base URL、设备标识 deviceId。
// 注意：登录 token / 会话由 Rust FFI 自己持久化（WxlikeClient 的 SQLite Cache/Outbox，
// CoreHandle 的 secrets.tsv + client.db），当前 FFI 没有把 secrets 后端暴露给 Swift，
// 因此这里**不**重复存 token，避免出现两套凭据。待 FFI 增加 secrets 端口后再迁移。

public enum KeychainError: Error, Equatable {
    case unexpectedStatus(OSStatus)
}

public final class KeychainStore {
    public static let shared = KeychainStore()

    private let service = "com.wxlike.mobile"
    private let deviceIdKey = "deviceId"
    private let baseURLKey = "serverBaseURL"

    private init() {}

    public func set(_ value: String, forKey key: String) throws {
        let data = Data(value.utf8)
        let baseQuery: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key,
        ]
        SecItemDelete(baseQuery as CFDictionary)

        var attributes = baseQuery
        attributes[kSecValueData as String] = data
        attributes[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlock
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
