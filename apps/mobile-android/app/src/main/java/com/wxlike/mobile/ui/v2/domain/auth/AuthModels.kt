package com.wxlike.mobile.ui.v2.domain.auth

/**
 * 登录域模型（B-2，照抄 A-1/A-2 domain 三层范式）。
 *
 * 本包只放 Kotlin 值类型与纯逻辑，**禁止 import uniffi**：FFI `FfiSmsChallenge / FfiQrTicket /
 * FfiQrPoll / SessionInfo` 只允许出现在 `com.wxlike.mobile.data.auth.AuthMappers`（data 层），
 * 由它投影成本文件的稳定模型。UI（ui/v2/pages/auth/LoginPage*）只依赖本文件类型与
 * [AuthRepository] 接口。
 *
 * 字段只投影登录页实际使用的部分（challengeId/maskedPhone/resendAfterMs、qrId、poll.state），
 * 不把未用 FFI 字段泄漏进 domain 契约；行为与旧 旧合集·LoginPage 逐字一致。
 */

/** 短信验证码挑战（来源 FFI FfiSmsChallenge）。 */
data class AuthSmsChallenge(
    /** 挑战 id；重发/校验时回传。 */
    val challengeId: String,
    /** 服务端脱敏后的手机号（如 138****1234），用于「验证码已发送至 …」提示。 */
    val maskedPhone: String,
    /** 服务端裁定的重发间隔（毫秒）；UI 缺省回退 60s。 */
    val resendAfterMs: Long,
)

/** 扫码登录建票结果（来源 FFI FfiQrTicket）；UI 只用 qrId 做轮询键与伪矩阵种子。 */
data class AuthQrTicket(
    val qrId: String,
)

/** 扫码轮询结果（来源 FFI FfiQrPoll）；[state] 为服务端原始状态字符串，UI 原样映射文案。 */
data class AuthQrPoll(
    val state: String,
)
