package com.wxlike.mobile.core.session

/**
 * 会话恢复/保存/退出的纯编排（不依赖 Android / native，JVM 单测可直接跑）。
 *
 * 闭环：
 *  - 冷启动 [restore]：[SessionStore.load] 解密 → 成功则写 [SessionTokenHolder] 并经
 *    [SessionTokenInjector] 调 WxlikeClient.set_token 注入唯一业务核心；无凭证 → 未登录；
 *    篡改/密钥失效/Keystore 不可用 → 拒绝恢复、清内存与核心 token、显式降级未登录并带原因；
 *    **注入通道未就绪（生产实现以 WxlikeCore 就绪为准，[SessionTokenInjector.isReady]=false）
 *    时绝不报 Restored**：此时 inject 是空操作，报 Restored 会让 UI 进会话列表后业务请求全部
 *    401，必须落到 [SessionRestoreOutcome.Rejected]("WxlikeCore 未就绪") 并如实展示。
 *  - 冷启动 access 已过期（[SessionCredential.isExpired]）且持有 refresh：**先做一次统一刷新**
 *    （生产由 AppContainer 注入 `{ refreshSessionAfterUnauthorized() }`，底层走 FFI
 *    `refresh_session()` 单飞/轮换状态机），拿到新 access 后才注入并进会话列表（旧 access
 *    绝不注入），轮换后的 refresh 由 AppContainer 整体覆盖落盘；
 *    - 刷新因网络/5xx 失败（[SessionRefreshOutcome.Unavailable]）：**不清密文、不踢登录**，
 *      返回 [SessionRestoreOutcome.TemporarilyUnavailable]，保留凭证，网络恢复后可再次续期；
 *    - 服务端明确拒绝（[SessionRefreshOutcome.Failed]，refresh 重放吊销/过期/缺 refresh）：
 *      刷新适配通常已清密文，协调器再幂等兜底清 store/holder/核心 token，落
 *      [SessionRestoreOutcome.Rejected] 进登录页。
 *  - access 仍在有效期（或过期时间未知 expiresAtMs=0）：**不触发刷新**，直接注入。
 *  - 登录成功 [saveAfterLogin]：加密落盘 → 成功才写内存并注入；失败返回 [SessionSaveResult.Failed]。
 *  - 退出 [logout]：清密文 + 清内存副本 + 清核心 token，三者缺一不可。
 */
class SessionRestoreCoordinator(
    private val store: SessionStore,
    private val holder: SessionTokenHolder,
    private val injector: SessionTokenInjector,
    /**
     * 冷启动过期时的统一刷新端口（issue #685：不再依赖已删除的 SessionRefreshCoordinator 类型）。
     * 生产注入 `{ refreshSessionAfterUnauthorized() }`（AppContainer → FFI `refresh_session()`）；
     * 测试可传任意 `suspend () -> SessionRefreshOutcome` 替身。null 表示不做冷启动刷新。
     */
    private val refresh: (suspend () -> SessionRefreshOutcome)? = null,
    private val clock: () -> Long = { System.currentTimeMillis() },
    private val expirySkewMs: Long = SessionCredential.DEFAULT_EXPIRY_SKEW_MS,
) {

    /**
     * 冷启动恢复结果（suspend：过期且有 refresh 时会先 await 一次单飞刷新）。
     * [Rejected] 携带可上报/可展示的降级原因；[TemporarilyUnavailable] 表示凭证保留、
     * 仅网络瞬时不可用，UI 不得把它当登出。
     */
    suspend fun restore(): SessionRestoreOutcome {
        return when (val result = store.load()) {
            is SessionRestoreResult.Restored -> {
                if (!injector.isReady()) {
                    // 假恢复防线（issue #514 P0-1）：生产注入器以 WxlikeCore（业务请求真实通道）
                    // 就绪为准；未就绪时注入是空操作，绝不能对外表现为已登录。
                    // 只清内存副本与核心 token（密文保留，待核心重试成功后可再次恢复），
                    // 落到 Rejected 让 UI 停在登录页并展示真实原因。
                    holder.clear()
                    runCatching { injector.clearToken() }
                    SessionRestoreOutcome.Rejected(
                        "业务核心（WxlikeCore）未就绪，登录态暂无法注入，请重试或重新登录",
                    )
                } else {
                    restoreRestored(result.credential)
                }
            }

            SessionRestoreResult.Empty -> {
                holder.clear()
                runCatching { injector.clearToken() }
                SessionRestoreOutcome.LoggedOut
            }

            is SessionRestoreResult.Rejected -> {
                // 拒绝恢复：内存副本与核心 token 都不得残留，显式停在未登录态。
                holder.clear()
                runCatching { injector.clearToken() }
                SessionRestoreOutcome.Rejected(result.reason)
            }
        }
    }

    /** 已解密且注入通道就绪后的恢复：按 access 有效期决定是否先刷新。 */
    private suspend fun restoreRestored(credential: SessionCredential): SessionRestoreOutcome {
        val expired = credential.isExpired(clock(), expirySkewMs)
        if (expired && credential.hasRefreshToken() && refresh != null) {
            return when (val outcome = refresh.invoke()) {
                is SessionRefreshOutcome.Refreshed,
                is SessionRefreshOutcome.RefreshedUnpersisted,
                -> {
                    // 只注入刷新后的完整新凭证；旧 access 绝不能注入（否则首请求仍 401）。
                    // Unpersisted 也走这里：本次进程内会话可用，落盘问题只影响下次冷启动。
                    val newCredential = outcome.credential
                    holder.set(newCredential)
                    // FFI 刷新成功时新令牌已在 FFI 内存；这里再经 injectCredential 把完整
                    // access/refresh/expires 显式写齐（生产实现走 set_session_credentials），
                    // 失败则收敛为临时不可用，绝不假报 Restored。
                    val injectResult = runCatching { injector.injectCredential(newCredential) }
                    if (injectResult.isSuccess) {
                        SessionRestoreOutcome.Restored(newCredential)
                    } else {
                        SessionRestoreOutcome.TemporarilyUnavailable(
                            "新登录态已刷新但注入业务核心失败，本次暂不可用，请重试",
                            newCredential,
                        )
                    }
                }

                is SessionRefreshOutcome.RefreshedInjectionFailed -> {
                    // 轮换已成功但核心注入失败：绝不宣告 Restored（假恢复，后续请求仍 401），
                    // 也不按 Failed 踢登录。保留 holder 中的新凭证——切勿用旧凭证覆盖：旧 refresh
                    // 已被服务端消费，覆盖后重试会拿已死旧票撞重放吊销；落 TemporarilyUnavailable
                    // 让 UI 给重试，重试时 holder 的新 refresh 可再次续期。
                    holder.set(outcome.credential)
                    SessionRestoreOutcome.TemporarilyUnavailable(outcome.reason, outcome.credential)
                }

                is SessionRefreshOutcome.Unavailable -> {
                    // 网络/5xx 瞬时失败：刷新适配未清密文。保留内存凭证副本，但**不注入
                    // 已过期的 access**（注入即 401）；UI 以「临时不可用」提示并提供重试，
                    // 网络恢复后再次冷启动/重试即可续期，绝不踢回登录页。
                    holder.set(credential)
                    SessionRestoreOutcome.TemporarilyUnavailable(outcome.reason, credential)
                }

                is SessionRefreshOutcome.Failed -> {
                    // 服务端明确拒绝/缺 refresh/核心未就绪：刷新适配通常已清密文与核心 token；
                    // 这里再做一次幂等兜底（store.clear / holder.clear / injector.clearToken），
                    // 保证任何 Failed 端口返回都不残留过期密文或内存副本，落 Rejected 进登录页。
                    runCatching { store.clear() }
                    holder.clear()
                    runCatching { injector.clearToken() }
                    SessionRestoreOutcome.Rejected(outcome.reason)
                }
            }
        }

        // access 仍有效，或过期时间未知（expiresAtMs=0，如 v1/v2 老密文/密码登录）：
        // 不触发冷启动刷新，直接注入完整凭证（含 refresh/expires，供运行期 401 续期）；
        // 未知过期的兜底由运行期 401（SessionRequestRetry）负责。
        holder.set(credential)
        injector.injectCredential(credential)
        return SessionRestoreOutcome.Restored(credential)
    }

    /** 登录成功后持久化；仅在加密落盘成功时更新内存与核心注入。 */
    fun saveAfterLogin(credential: SessionCredential): SessionSaveResult {
        val result = store.save(credential)
        if (result is SessionSaveResult.Saved) {
            holder.set(credential)
            injector.injectCredential(credential)
        }
        return result
    }

    /** 退出登录：密文、内存副本、核心 token 全部清除。 */
    fun logout() {
        store.clear()
        holder.clear()
        runCatching { injector.clearToken() }
    }
}

/** 冷启动恢复对外结果。 */
sealed interface SessionRestoreOutcome {
    data class Restored(val credential: SessionCredential) : SessionRestoreOutcome
    data object LoggedOut : SessionRestoreOutcome

    /** 密文被篡改 / 密钥失效 / Keystore 不可用 / 服务端拒绝 refresh：已降级未登录，[reason] 必须上报/展示。 */
    data class Rejected(val reason: String) : SessionRestoreOutcome

    /**
     * access 过期但刷新因网络/5xx 瞬时失败：**凭证保留、未清密文、未踢登录**。
     * [credential] 为保留的本地凭证（含旧 refresh），UI 应提示「网络临时不可用，稍后重试」。
     */
    data class TemporarilyUnavailable(
        val reason: String,
        val credential: SessionCredential,
    ) : SessionRestoreOutcome
}
