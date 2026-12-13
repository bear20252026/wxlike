package com.wxlike.mobile.data.auth

import com.wxlike.mobile.ui.v2.domain.auth.AuthQrPoll
import com.wxlike.mobile.ui.v2.domain.auth.AuthQrTicket
import com.wxlike.mobile.ui.v2.domain.auth.AuthSmsChallenge
import uniffi.wxlike_ffi.FfiQrPoll
import uniffi.wxlike_ffi.FfiQrTicket
import uniffi.wxlike_ffi.FfiSmsChallenge

/**
 * 登录线 FFI → domain 映射（B-2，架构边界 D6：只有 data 层允许 import uniffi）。
 *
 * UI 层只消费 `ui.v2.domain.auth.*`；FFI 字段改名/枚举调整只影响本文件。
 * 与 A-1 `data/chat/ChatMappers.kt`、A-2 `data/me/MeMappers.kt` 同范式：扩展函数 + 纯投影，不做 IO。
 * 只投影登录页实际使用的字段，避免把未用 FFI 字段泄漏进 domain 契约。
 */

/** FfiSmsChallenge → [AuthSmsChallenge]（challengeId/maskedPhone/resendAfterMs）。 */
fun FfiSmsChallenge.toAuthSmsChallenge(): AuthSmsChallenge = AuthSmsChallenge(
    challengeId = challengeId,
    maskedPhone = maskedPhone,
    resendAfterMs = resendAfterMs,
)

/** FfiQrTicket → [AuthQrTicket]（仅 qrId 用于轮询键与占位矩阵种子）。 */
fun FfiQrTicket.toAuthQrTicket(): AuthQrTicket = AuthQrTicket(
    qrId = qrId,
)

/** FfiQrPoll → [AuthQrPoll]（state 为服务端原始字符串，UI 原样映射中文文案）。 */
fun FfiQrPoll.toAuthQrPoll(): AuthQrPoll = AuthQrPoll(
    state = state,
)
