import Foundation

// MARK: - 错误映射
//
// 把 UniFFI 抛出的 WxlikeError（crates/ffi/src/error.rs）统一映射到 UI 可分支的
// CoreFailure。旧的 CoreHandle 帧模型（CoreConfig / CoreActionRequest / CoreEvent /
// CoreResultFrame / CoreErrorFrame / JSONValue）随第二内核一起删除。

public enum CoreFailure: Error, Equatable, Sendable {
    case unauthorized(String)
    case offline(String)
    case notImplemented(String)
    case conflict(String)
    case permission(String)
    case invalid(String)
    case disposed(String)
    case timeout(String)
    case unexpected(String)
    /// 服务端短信通道未配置（501 SMS_CHANNEL_NOT_CONFIGURED）。
    /// 该码由服务端在错误 detail/message 中带回；Rust 侧不产生它，这里只做如实识别与展示。
    case smsChannelNotConfigured(String)

    public var message: String {
        switch self {
        case .unauthorized(let m),
             .offline(let m),
             .notImplemented(let m),
             .conflict(let m),
             .permission(let m),
             .invalid(let m),
             .disposed(let m),
             .timeout(let m),
             .unexpected(let m),
             .smsChannelNotConfigured(let m):
            return m
        }
    }

    /// 映射 WxlikeClient 方法抛出的 WxlikeError（生成枚举，同模块编译）。
    public static func from(_ error: WxlikeError) -> CoreFailure {
        switch error {
        case .network(let detail): return .offline(detail)
        case .unauthorized(let detail): return .unauthorized(detail)
        case .permission(let detail): return .permission(detail)
        case .unexpected(let detail): return .unexpected(detail)
        case .invalid(let detail): return .invalid(detail)
        case .disposed(let detail): return .disposed(detail)
        case .notImplemented(let detail): return .notImplemented(detail)
        case .commerce(let code, let detail): return .unexpected("[\(code)] \(detail)")
        }
    }

    /// 服务端错误体里的稳定码归一（保留给非 FFI 错误文本场景）。
    public static func from(domainCode code: String, message: String) -> CoreFailure {
        switch code {
        case "unauthorized": return .unauthorized(message)
        case "forbidden": return .permission(message)
        case "unavailable", "timeout", "rate_limited", "cancelled": return .offline(message)
        case "conflict", "blocked", "precondition": return .conflict(message)
        case "invalid_argument", "payload_too_large": return .invalid(message)
        case "not_implemented": return .notImplemented(message)
        case "internal": return .unexpected(message)
        default: return .unexpected(message)
        }
    }

    /// 识别服务端短信通道未配置错误（501 / SMS_CHANNEL_NOT_CONFIGURED）。
    public static func isSmsChannelNotConfigured(_ text: String) -> Bool {
        let upper = text.uppercased()
        if upper.contains("SMS_CHANNEL_NOT_CONFIGURED") { return true }
        // 兜底：HTTP 501 且明确提到 SMS/短信通道。
        return upper.contains("501") && (upper.contains("SMS") || text.contains("短信"))
    }
}
