use super::*;

/// FFI 事件帧（S2 / ADR-29）：poll 与 subscribe 推出的每条消息都是这些**类型化
/// 帧**之一，serde 序列化而非手写 `json!`。
///
/// 关键：result 帧把规范 [`ActionResult`] 整个 flatten 进来——`action_id` /
/// `status` / `data` / `error` / `cursor` / `completed_at_ms` 与
/// `action.schema.json` 逐字段一致，生成的 `decodeActionResult` 能直接解
/// `frame.result`。旧手写形状把业务数据包在 `payload`（= 重序列化的 outcome，
/// 含重复 status）、丢掉 cursor、把失败拍平成 code/message——那套与契约不同源，
/// 生成解码器解不了（2026-11-16 审计根因 1）。这里以规范类型为唯一事实源。
///
/// 帧只多两个传输层字段：`kind`（分流判别）与 `request_id`（对齐并发请求）。
#[derive(Serialize)]
pub(super) struct ResultFrame<'a> {
    pub(super) kind: &'static str,
    pub(super) request_id: &'a str,
    #[serde(flatten)]
    pub(super) result: &'a ActionResult,
}

#[derive(Serialize)]
pub(super) struct ErrorFrame<'a> {
    pub(super) kind: &'static str,
    pub(super) request_id: &'a str,
    pub(super) error: &'a DomainError,
    pub(super) retryable: bool,
}

#[derive(Serialize)]
pub(super) struct FatalFrame<'a> {
    pub(super) kind: &'static str,
    pub(super) message: &'a str,
}

/// 结果帧：规范 ActionResult 整个 flatten，生成解码器可直接解（S2）。
pub(super) fn result_json(request_id: &str, result: &ActionResult) -> String {
    serde_json::to_string(&ResultFrame {
        kind: "result",
        request_id,
        result,
    })
    .unwrap_or_else(|_| json!({"kind": "fatal", "message": "结果序列化失败"}).to_string())
}

/// 传输层错误帧（取消 / 投递失败等，非动作业务失败——后者走 result 帧的
/// status=failed + error）。error 用规范 DomainError 序列化。
pub(super) fn error_json(request_id: &str, error: &DomainError) -> String {
    serde_json::to_string(&ErrorFrame {
        kind: "error",
        request_id,
        error,
        retryable: error.is_retryable(),
    })
    .unwrap_or_else(|_| json!({"kind": "fatal", "message": "错误序列化失败"}).to_string())
}
