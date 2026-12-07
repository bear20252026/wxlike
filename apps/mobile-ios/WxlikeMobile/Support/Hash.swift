import Foundation
import CryptoKit
import Security

// MARK: - 哈希 / 随机数 / PKCE
//
// 图片上传前对字节算 SHA-256（media.upload.start 的 digest 与分片 digest），
// 以及二维码登录发起端生成 PKCE verifier（RFC 7636，43–128 位非保留字符）。

public enum Hash {
    /// SHA-256 十六进制小写（与 Rust 侧 digest 口径一致：hex）。
    public static func sha256Hex(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    public static func sha256Hex(_ string: String) -> String {
        sha256Hex(Data(string.utf8))
    }

    /// 加密安全随机字节（SecRandomCopyBytes）。
    public static func randomBytes(count: Int) -> Data {
        var bytes = [UInt8](repeating: 0, count: count)
        let status = SecRandomCopyBytes(kSecRandomDefault, count, &bytes)
        // 系统随机源失败属于不可恢复的环境错误；直接崩溃比返回弱随机更安全。
        precondition(status == errSecSuccess, "SecRandomCopyBytes 失败：\(status)")
        return Data(bytes)
    }

    /// 生成 PKCE code_verifier：长度 43–128，字符集 [A-Za-z0-9-._~]。
    public static func pkceVerifier(length: Int = 64) -> String {
        let clamped = min(128, max(43, length))
        let alphabet = Array("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~")
        let random = randomBytes(count: clamped)
        return String(random.map { alphabet[Int($0) % alphabet.count] })
    }
}
