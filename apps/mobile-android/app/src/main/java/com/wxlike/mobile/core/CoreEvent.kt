package com.wxlike.mobile.core

import org.json.JSONObject

/**
 * CoreHandle `subscribe` / `poll` 推出的类型化事件帧（按 `kind` 判别）。
 *
 * 注意：Rust 侧 `EventSink.on_event(event_json: String)` 回调的是**帧 JSON 字符串**
 * （`core_handle.rs` 的 `EventSink` trait），不是已经反序列化好的 Kotlin 对象；
 * 这里在 Kotlin 侧把帧解码成密封类，等价于"类型化事件"。
 */
sealed class CoreEvent {
    /** 规范 ActionResult 整个 flatten 进来的成功帧（status=ok）。 */
    data class Result(
        val requestId: String,
        val actionId: String,
        val status: String,
        val data: Any?,
        val cursor: String?,
        val completedAtMs: Long,
    ) : CoreEvent()

    /** 传输层/动作失败帧（error 内嵌规范 DomainError）。 */
    data class Error(
        val requestId: String,
        val code: String,
        val message: String,
        val retryable: Boolean,
        val raw: JSONObject,
    ) : CoreEvent()

    /** 工作线程致命错误（如 tokio 运行时创建失败）。 */
    data class Fatal(val message: String) : CoreEvent()

    /** 有界队列溢出元信息：消费者应据此重同步，而不是静默缺数据。 */
    data class Overflow(val dropped: Int) : CoreEvent()

    /** 无法识别的帧（向前兼容：不崩，保留原文）。 */
    data class Unknown(val raw: String) : CoreEvent()
}

/** 把一帧 JSON 字符串解码为 [CoreEvent]。 */
object FrameDecoder {
    fun parse(text: String): CoreEvent {
        val obj = runCatching { JSONObject(text) }.getOrNull() ?: return CoreEvent.Unknown(text)
        return when (val kind = obj.optString("kind")) {
            "result" -> CoreEvent.Result(
                requestId = obj.optString("request_id"),
                actionId = obj.optString("action_id"),
                status = obj.optString("status"),
                data = obj.opt("data"),
                cursor = obj.optString("cursor").takeIf { it.isNotEmpty() },
                completedAtMs = obj.optLong("completed_at_ms"),
            )

            "error" -> {
                val err = obj.optJSONObject("error")
                CoreEvent.Error(
                    requestId = obj.optString("request_id"),
                    code = err?.optString("code")?.takeIf { it.isNotEmpty() } ?: "unknown",
                    message = err?.optString("message")?.takeIf { it.isNotEmpty() } ?: text,
                    retryable = obj.optBoolean("retryable", false),
                    raw = obj,
                )
            }

            "fatal" -> CoreEvent.Fatal(obj.optString("message", text))
            "overflow" -> CoreEvent.Overflow(obj.optInt("dropped", 0))
            else -> CoreEvent.Unknown(text)
        }
    }
}
