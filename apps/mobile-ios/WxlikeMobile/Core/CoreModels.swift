import Foundation

// MARK: - CoreHandle 打开配置
//
// 对应 Rust `CoreHandle::open(config_json)`：config_json 形如
// `{"base_url":"http://...","data_dir":"/path"}`（见 crates/ffi/src/core_handle.rs）。
// data_dir 由 App 传入 Application Support 下的私有目录；Rust 在其中建
// client.db / client.lock / secrets.tsv（见 crates/client-native/src/core.rs）。

public struct CoreConfig: Sendable {
    public let baseURL: String
    public let dataDir: String

    public init(baseURL: String, dataDir: String) {
        self.baseURL = baseURL
        self.dataDir = dataDir
    }

    public func jsonString() throws -> String {
        let object: [String: String] = [
            "base_url": baseURL,
            "data_dir": dataDir,
        ]
        let data = try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
        guard let text = String(data: data, encoding: .utf8) else {
            throw CoreFailure.invalid("CoreConfig 无法编码为 UTF-8 JSON")
        }
        return text
    }
}

// MARK: - 一条 ActionRequest（CoreHandle.dispatch 的入参）
//
// 线形状见 crates/types/src/action.rs 的 ActionRequest：action_id / params /
// idempotency_key（写命令必填，由 client-core Session 强制）。trace_id / contract
// 缺省由 Rust 补，Swift 侧不臆造。

public struct CoreActionRequest: Sendable {
    public let actionId: String
    public let params: [String: Any]
    public let idempotencyKey: String?

    public init(
        actionId: String,
        params: [String: Any] = [:],
        idempotencyKey: String? = nil
    ) {
        self.actionId = actionId
        self.params = params
        self.idempotencyKey = idempotencyKey
    }

    public func jsonString() throws -> String {
        var object: [String: Any] = [
            "action_id": actionId,
            "params": params,
        ]
        if let key = idempotencyKey, !key.isEmpty {
            object["idempotency_key"] = key
        }
        let data = try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
        guard let text = String(data: data, encoding: .utf8) else {
            throw CoreFailure.invalid("ActionRequest 无法编码为 UTF-8 JSON")
        }
        return text
    }
}

// MARK: - 帧模型（CoreHandle poll / EventSink 推出的 JSON）
//
// 帧形状以 crates/ffi/src/core_handle.rs 的 ResultFrame / ErrorFrame /
// FatalFrame 为准：
//   result  : {kind:"result", request_id, action_id, status, data?, error?, cursor?, completed_at_ms}
//   error   : {kind:"error", request_id, error:{code,message,...}, retryable}
//   fatal   : {kind:"fatal", message}
//   overflow: {kind:"overflow", dropped}

/// 任意 JSON 值（result 帧的 data 字段形状随 action 变化）。
public enum JSONValue: Decodable, Encodable, Sendable {
    case string(String)
    case number(Double)
    case bool(Bool)
    case object([String: JSONValue])
    case array([JSONValue])
    case null

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() { self = .null; return }
        if let value = try? container.decode(Bool.self) { self = .bool(value); return }
        if let value = try? container.decode(Double.self) { self = .number(value); return }
        if let value = try? container.decode(String.self) { self = .string(value); return }
        if let value = try? container.decode([String: JSONValue].self) { self = .object(value); return }
        if let value = try? container.decode([JSONValue].self) { self = .array(value); return }
        throw DecodingError.typeMismatch(
            JSONValue.self,
            DecodingError.Context(codingPath: decoder.codingPath, debugDescription: "不支持的 JSON 值")
        )
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .string(let v): try container.encode(v)
        case .number(let v): try container.encode(v)
        case .bool(let v): try container.encode(v)
        case .object(let v): try container.encode(v)
        case .array(let v): try container.encode(v)
        case .null: try container.encodeNil()
        }
    }
}

/// 规范 DomainError 的 JSON 形态（crates/types/src/error.rs，serde tag=code）。
/// 13 个码见 contracts/mobile/ffi-binding.md §4.2；rate_limited 带 retry_after_ms。
public struct CoreDomainError: Decodable, Sendable {
    public let code: String
    public let message: String
    public let field: String?
    public let retryAfterMs: Int64?

    enum CodingKeys: String, CodingKey {
        case code, message, field
        case retryAfterMs = "retry_after_ms"
    }
}

/// kind == "result" 帧。status 为 ok / empty / failed（ActionOutcome 的 snake_case tag）。
public struct CoreResultFrame: Decodable, Sendable {
    public let kind: String
    public let requestId: String
    public let actionId: String?
    public let status: String?
    public let data: JSONValue?
    public let error: CoreDomainError?
    public let completedAtMs: Int64?

    enum CodingKeys: String, CodingKey {
        case kind
        case requestId = "request_id"
        case actionId = "action_id"
        case status
        case data
        case error
        case completedAtMs = "completed_at_ms"
    }

    /// 把 data 解码成具体 Codable 类型；data 缺失或类型不符时抛错（不伪造空数据）。
    public func decodeData<T: Decodable>(_ type: T.Type) throws -> T {
        guard let data = data else {
            throw CoreFailure.unexpected("结果帧缺少 data（action=\(actionId ?? "?")）")
        }
        let jsonData = try JSONEncoder().encode(data)
        return try JSONDecoder().decode(T.self, from: jsonData)
    }
}

/// kind == "error" 帧（传输层/取消等，非动作业务失败；业务失败走 result status=failed）。
public struct CoreErrorFrame: Decodable, Sendable {
    public let kind: String
    public let requestId: String
    public let error: CoreDomainError
    public let retryable: Bool
}

/// EventSink / poll 统一推出的事件。
public enum CoreEvent: Sendable {
    case result(CoreResultFrame)
    case error(CoreErrorFrame)
    case overflow(dropped: Int)
    case fatal(message: String)
    case unparsed(raw: String)
}

// MARK: - 错误映射
//
// 把 UniFFI 抛出的 WxlikeError（crates/ffi/src/error.rs）与 result 帧里的
// DomainError.code 统一映射到 UI 可分支的 CoreFailure。任务要求至少覆盖
// Unauthorized / Offline / NotImplemented / Conflict。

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

    /// 映射 CoreHandle 方法抛出的 WxlikeError（生成枚举，同模块编译）。
    public static func from(_ error: WxlikeError) -> CoreFailure {
        switch error {
        case .network(let detail): return .offline(detail)
        case .unauthorized(let detail): return .unauthorized(detail)
        case .permission(let detail): return .permission(detail)
        case .unexpected(let detail): return .unexpected(detail)
        case .invalid(let detail): return .invalid(detail)
        case .disposed(let detail): return .disposed(detail)
        case .notImplemented(let detail): return .notImplemented(detail)
        }
    }

    /// 映射 result 帧 status=failed 里的 DomainError.code。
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
    /// 只做字符串特征识别，不臆造该错误在 Rust 侧的存在。
    public static func isSmsChannelNotConfigured(_ text: String) -> Bool {
        let upper = text.uppercased()
        if upper.contains("SMS_CHANNEL_NOT_CONFIGURED") { return true }
        // 兜底：HTTP 501 且明确提到 SMS/短信通道。
        return upper.contains("501") && (upper.contains("SMS") || text.contains("短信"))
    }
}
