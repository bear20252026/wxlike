import Foundation
import Security

/// iOS Keychain → Rust `Secrets` 端口的桥接实现（B3）。
///
/// Rust `WxlikeClient` 的会话状态机决定何时读写/清理凭证；本类只负责把 `SecretStore`
/// 回调的 key/bytes 落到系统 Keychain（`kSecClassGenericPassword`，设备专属、
/// `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`）。Rust 侧固定只存
/// `session.credentials.v1` 一条 JSON 载荷；Keychain 自身负责静态保护，UserDefaults/SQLite
/// 不出现明文 token。所有失败返回 `false`/`nil`，不抛异常穿过回调边界。
public final class KeychainSecretStore: SecretStore, @unchecked Sendable {
    private let service = "com.wxlike.mobile.rust-secrets"

    public init() {}

    public func get(key: String) -> Data? {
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
        return data
    }

    public func put(key: String, value: Data) -> Bool {
        let baseQuery: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key,
        ]
        // 先删后加保证覆盖写是原子可见的新值（与 Android commit 语义一致）。
        SecItemDelete(baseQuery as CFDictionary)
        var attributes = baseQuery
        attributes[kSecValueData as String] = value
        attributes[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let status = SecItemAdd(attributes as CFDictionary, nil)
        return status == errSecSuccess
    }

    public func delete(key: String) -> Bool {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key,
        ]
        let status = SecItemDelete(query as CFDictionary)
        return status == errSecSuccess || status == errSecItemNotFound
    }
}
