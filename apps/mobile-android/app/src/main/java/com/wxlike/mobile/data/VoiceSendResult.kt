package com.wxlike.mobile.data

/**
 * 语音发送的 UI 安全结果。
 *
 * data 层把 FFI `SendOutcome` 投影成不依赖 `uniffi` 的普通模型（架构 D6：只有 data 层
 * 允许 import FFI）；UI 只读取 [success]/[msgId]/[error]，不直接碰 `OutboxState`。
 * 失败不返回假成功：[success]=false 时 [error] 为可展示原因，调用方应停在失败态可重试。
 *
 * 保留在 `com.wxlike.mobile.data` 包（而非 data.media 子包），使
 * `ui.feature.voice.VoiceRecordStateHolder` 的既有 import 不变。
 */
data class VoiceSendResult(
    val success: Boolean,
    val msgId: String,
    val error: String,
)
