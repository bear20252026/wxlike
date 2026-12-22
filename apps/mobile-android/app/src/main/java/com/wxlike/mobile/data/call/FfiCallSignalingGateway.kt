package com.wxlike.mobile.data.call

import com.wxlike.mobile.core.CoreFailure
import com.wxlike.mobile.core.WxlikeCore
import com.wxlike.mobile.data.session.SessionExecutor
import uniffi.wxlike_ffi.FfiCallIceInfo
import uniffi.wxlike_ffi.FfiCallSession

/**
 * 通话信令网关的 FFI 薄适配（issue #685：下线 Android 重复 HTTP 胶水）。
 *
 * 旧实现 `AndroidHttpCallSignalingGateway` 在 Kotlin 侧用 HttpURLConnection 重放
 * `/api/call/…` 并内部自造 401 刷新重试；现统一为：
 *  1. 传输/鉴权/错误分类全部走 Rust FFI（[WxlikeCore.callInvite] 等，`self.http()` 自动带
 *     当前 access token，`classify` 保留 HTTP 状态/服务端 error code）；
 *  2. 401 由 [SessionExecutor.withSessionRetry] 捕获 [CoreFailure.Unauthorized] →
 *     AppContainer 统一 FFI `refresh_session()` → 重试原请求恰好一次，**不另造第二套刷新**；
 *  3. FFI Record 映射回本文件契约的 [CallSessionDto]/[CallIceInfo]，UI 零业务改动。
 *
 * 本类只依赖 [WxlikeCore] 与 data 层契约，不直接 import uniffi 生成类型之外的传输细节；
 * 核心未就绪时抛 [CoreFailure.Unexpected]，由 SessionExecutor/UI 如实失败，绝不假成功。
 */
class FfiCallSignalingGateway(
    private val wxlikeProvider: () -> WxlikeCore?,
    private val sessionExecutor: SessionExecutor,
) : CallSignalingGateway {

    override suspend fun invite(calleeId: String, kind: CallKind, convId: String?): CallSessionDto =
        executeSession { core -> core.callInvite(calleeId, kind.wire, convId) }

    override suspend fun accept(callId: String): CallSessionDto =
        executeSession { core -> core.callAccept(callId) }

    override suspend fun decline(callId: String): CallSessionDto =
        executeSession { core -> core.callDecline(callId) }

    override suspend fun hangup(callId: String): CallSessionDto =
        executeSession { core -> core.callHangup(callId) }

    override suspend fun ice(): CallIceInfo =
        try {
            sessionExecutor.withSessionRetry {
                val core = wxlikeProvider()
                    ?: throw CoreFailure.Unexpected("WxlikeCore 未就绪，无法探测 ICE")
                core.callIce()
            }.toIceInfo()
        } catch (e: CoreFailure) {
            throw CallSignalingException(
                "ICE 探测失败：${e.message ?: e.stableCode()}",
                errorCodeOf(e),
                e,
            )
        }

    /**
     * 统一包裹 invite/accept/decline/hangup：先经 SessionExecutor 跑 401→刷新→重试一次，
     * 再把 FFI 记录映射为契约 DTO；[CoreFailure] 在重试耗尽后转成
     * [CallSignalingException]（保留 code 供 UI 分支），其余异常（含刷新临时不可用）原样上抛。
     */
    private suspend fun executeSession(
        block: suspend (WxlikeCore) -> FfiCallSession,
    ): CallSessionDto {
        val session = try {
            sessionExecutor.withSessionRetry {
                val core = wxlikeProvider()
                    ?: throw CoreFailure.Unexpected("WxlikeCore 未就绪，无法发起通话信令")
                block(core)
            }
        } catch (e: CoreFailure) {
            throw CallSignalingException(
                "通话信令请求失败：${e.message ?: e.stableCode()}",
                errorCodeOf(e),
                e,
            )
        }
        return session.toDto()
    }

    private fun FfiCallSession.toDto(): CallSessionDto = CallSessionDto(
        id = id,
        convId = convId,
        callerId = callerId,
        calleeId = calleeId,
        kind = CallKind.fromWire(kind),
        state = state,
        createdAtMs = createdAt,
        endedAtMs = endedAt,
    )

    private fun FfiCallIceInfo.toIceInfo(): CallIceInfo = CallIceInfo(
        enabled = enabled,
        reason = reason,
        uris = uris,
        credentialEndpoint = credentialEndpoint,
    )

    /**
     * 从 FFI 错误 detail 提取稳定 code：优先服务端 error 短码（expect_json 拼在状态码前，
     * 如 `ILLEGAL_CALL_TRANSITION (409)` / `UNAUTHORIZED (401)`），其次 `HTTP_<status>`，
     * 最后回退 [CoreFailure.stableCode]。
     */
    private fun errorCodeOf(e: CoreFailure): String {
        val detail = e.message.orEmpty()
        val status = Regex("\\((\\d{3})\\)\\s*(?:\\[\\d{3}])?\\s*$")
            .find(detail)?.groupValues?.get(1)
        val beforeStatus = detail.substringBeforeLast(" (", missingDelimiterValue = "").trim()
        val serverToken = beforeStatus.takeIf { it.isNotEmpty() && !it.contains(' ') }
        return serverToken ?: status?.let { "HTTP_$it" } ?: e.stableCode()
    }
}
