import Foundation

// MARK: - CoreHandle 的 Swift concurrency 适配层
//
// 对应 Rust `crates/ffi/src/core_handle.rs`：
//   CoreHandle.open(config_json) / dispatch(request_json) / poll(timeout_ms)
//   / subscribe(sink) / cancel(request_id) / pending() / dispose()
// 以及 `#[uniffi::export(callback_interface)] trait EventSink { on_event(event_json) }`。
//
// 设计：
// - CoreGateway 是 actor，串行化对同一个 CoreHandle 的访问与待关联请求表；
// - 阻塞式 FFI 调用统一经 runBlocking 放到 detached task，不阻塞 actor 执行器；
// - subscribe 注册的 CoreEventSink 把 Rust 分发线程上的 onEvent 转发进 actor，
//   再 yield 到 AsyncStream<CoreEvent>；
// - send(_:) 在 dispatch 拿到 request_id 后，按 result/error 帧的 request_id 关联，
//   把“投递 + 等待结果”包成 async throws；
// - poll 作为 EventSink 之外的兜底拉取；dispose 幂等并结束流、唤醒所有等待者。
//
// 生成物不在仓库（crates/ffi/generated 被 gitignore）。以下类型名以
// crates/ffi/generated/swift/wxlike_ffi.swift 为准（本环境已核对）：
// CoreHandle、CoreHandleProtocol、EventSink、WxlikeError。

public actor CoreGateway {
    private let handle: CoreHandle
    private var sink: CoreEventSink?
    private var continuation: AsyncStream<CoreEvent>.Continuation?
    private var pending: [String: CheckedContinuation<CoreResultFrame, Error>] = [:]

    /// EventSink / poll 统一事件流（result / error / overflow / fatal / 未解析原文）。
    public let events: AsyncStream<CoreEvent>

    private init(handle: CoreHandle) {
        self.handle = handle
        var streamContinuation: AsyncStream<CoreEvent>.Continuation?
        self.events = AsyncStream { continuation in
            streamContinuation = continuation
        }
        self.continuation = streamContinuation
    }

    /// 打开核心。config.dataDir 必须是 App 私有可写目录（Rust 会在其中建锁与库）。
    public static func open(config: CoreConfig) async throws -> CoreGateway {
        let json = try config.jsonString()
        let handle = try await runBlocking {
            try CoreHandle.open(configJson: json)
        }
        return CoreGateway(handle: handle)
    }

    /// 注册 EventSink，开始把每条结果/错误帧推进 events 流。可重复调用（Rust 支持多 sink）。
    public func startSubscribing() async throws {
        let handle = self.handle
        let sink = CoreEventSink { [weak self] rawEvent in
            Task { await self?.ingest(rawEvent) }
        }
        try await runBlocking {
            try handle.subscribe(sink: sink)
        }
        self.sink = sink
    }

    /// 投递一条 ActionRequest，立即返回 CoreHandle 分配的 request_id（req-N）。
    public func dispatch(_ request: CoreActionRequest) async throws -> String {
        let handle = self.handle
        let json = try request.jsonString()
        return try await runBlocking {
            try handle.dispatch(requestJson: json)
        }
    }

    /// 投递并等待对应 result 帧（按 request_id 关联）。status=failed 时抛 CoreFailure。
    public func send(
        _ request: CoreActionRequest,
        timeoutNanoseconds: UInt64 = 30_000_000_000
    ) async throws -> CoreResultFrame {
        let requestId = try await dispatch(request)
        return try await withCheckedThrowingContinuation { continuation in
            pending[requestId] = continuation
            Task { [weak self] in
                try? await Task.sleep(nanoseconds: timeoutNanoseconds)
                await self?.failPending(requestId, CoreFailure.timeout("请求 \(requestId) 等待结果超时"))
            }
        }
    }

    /// 兜底轮询：返回本批事件（CoreHandle.poll 成批返回 JSON 数组）。
    public func poll(timeoutMs: UInt64 = 1000) async -> [CoreEvent] {
        let handle = self.handle
        let raw = await runBlocking { handle.poll(timeoutMs: timeoutMs) }
        return Self.decodeBatch(raw)
    }

    public func cancel(requestId: String) async {
        let handle = self.handle
        await runBlocking { handle.cancel(requestId: requestId) }
    }

    public func pendingCount() async -> UInt32 {
        let handle = self.handle
        return await runBlocking { handle.pending() }
    }

    /// 销毁核心：停工作线程、释放单实例锁、结束事件流并唤醒所有等待者。幂等。
    public func dispose() async {
        let handle = self.handle
        await runBlocking { handle.dispose() }
        continuation?.finish()
        continuation = nil
        for (_, continuation) in pending {
            continuation.resume(throwing: CoreFailure.disposed("CoreHandle 已销毁"))
        }
        pending.removeAll()
        sink = nil
    }

    // MARK: - 事件分发与关联

    private func ingest(_ rawEvent: String) {
        let event = Self.decodeEvent(rawEvent)
        continuation?.yield(event)

        switch event {
        case .result(let frame):
            // status=failed 的业务失败帧也在这里转成错误抛出。
            if frame.status == "failed", let domainError = frame.error {
                let failure = CoreFailure.from(domainCode: domainError.code, message: domainError.message)
                resolve(frame.requestId, .failure(failure))
            } else {
                resolve(frame.requestId, .success(frame))
            }
        case .error(let frame):
            let failure = CoreFailure.from(domainCode: frame.error.code, message: frame.error.message)
            resolve(frame.requestId, .failure(failure))
        default:
            break
        }
    }

    private func resolve(_ requestId: String, _ outcome: Result<CoreResultFrame, Error>) {
        guard let continuation = pending.removeValue(forKey: requestId) else { return }
        switch outcome {
        case .success(let frame): continuation.resume(returning: frame)
        case .failure(let error): continuation.resume(throwing: error)
        }
    }

    private func failPending(_ requestId: String, _ error: Error) {
        guard let continuation = pending.removeValue(forKey: requestId) else { return }
        continuation.resume(throwing: error)
    }

    // MARK: - JSON 解码

    fileprivate static func decodeEvent(_ raw: String) -> CoreEvent {
        guard let data = raw.data(using: .utf8) else { return .unparsed(raw: raw) }

        if let frame = try? JSONDecoder().decode(CoreResultFrame.self, from: data),
           frame.kind == "result" {
            return .result(frame)
        }
        if let frame = try? JSONDecoder().decode(CoreErrorFrame.self, from: data),
           frame.kind == "error" {
            return .error(frame)
        }
        if let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let kind = object["kind"] as? String {
            switch kind {
            case "overflow":
                return .overflow(dropped: (object["dropped"] as? Int) ?? 0)
            case "fatal":
                return .fatal(message: (object["message"] as? String) ?? "core fatal")
            default:
                return .unparsed(raw: raw)
            }
        }
        return .unparsed(raw: raw)
    }

    fileprivate static func decodeBatch(_ raw: String) -> [CoreEvent] {
        guard let data = raw.data(using: .utf8),
              let array = try? JSONSerialization.jsonObject(with: data) as? [String] else {
            return []
        }
        return array.map { decodeEvent($0) }
    }
}

// MARK: - 阻塞 FFI 调用桥

/// 把同步阻塞的 UniFFI 调用放到 detached task，避免阻塞 actor 执行器/主线程。
/// 不约束 T: Sendable——生成的 record 仅声明 Equatable/Hashable（同模块编译，
/// 经 continuation 回传）；CoreHandle/WxlikeClient 句柄本身为 @unchecked Sendable。
func runBlocking<T>(_ work: @Sendable () throws -> T) async throws -> T {
    try await withCheckedThrowingContinuation { continuation in
        Task.detached {
            do {
                continuation.resume(returning: try work())
            } catch {
                continuation.resume(throwing: error)
            }
        }
    }
}

// MARK: - EventSink 实现

/// 实现生成的 `EventSink` 回调接口。Rust 在专用分发线程调用 onEvent，
/// 这里只做线程安全的闭包转发（闭包内 hop 回 actor）。
final class CoreEventSink: NSObject, EventSink, @unchecked Sendable {
    private let onEvent: (String) -> Void

    init(onEvent: @escaping (String) -> Void) {
        self.onEvent = onEvent
    }

    func onEvent(eventJson: String) {
        onEvent(eventJson)
    }
}
