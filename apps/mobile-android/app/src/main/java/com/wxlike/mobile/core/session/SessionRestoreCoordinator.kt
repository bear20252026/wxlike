package com.wxlike.mobile.core.session

/**
 * 会话恢复/保存/退出的纯编排（不依赖 Android / native，JVM 单测可直接跑）。
 *
 * 闭环：
 *  - 冷启动 [restore]：[SessionStore.load] 解密 → 成功则写 [SessionTokenHolder] 并经
 *    [SessionTokenInjector] 调 CoreHandle.setToken 注入核心；无凭证 → 未登录；
 *    篡改/密钥失效/Keystore 不可用 → 拒绝恢复、清内存与核心 token、显式降级未登录并带原因；
 *    **注入通道未就绪（gateway 为 null，[SessionTokenInjector.isReady]=false）时绝不报
 *    Restored**：此时 inject 是空操作，报 Restored 会让 UI 进会话列表后全部 401，
 *    必须落到 [SessionRestoreOutcome.Rejected]("gateway 未就绪") 并如实展示。
 *  - 登录成功 [saveAfterLogin]：加密落盘 → 成功才写内存并注入；失败返回 [SessionSaveResult.Failed]。
 *  - 退出 [logout]：清密文 + 清内存副本 + 清核心 token，三者缺一不可。
 */
class SessionRestoreCoordinator(
    private val store: SessionStore,
    private val holder: SessionTokenHolder,
    private val injector: SessionTokenInjector,
) {

    /** 冷启动恢复结果；[Rejected] 携带可上报/可展示的降级原因。 */
    fun restore(): SessionRestoreOutcome {
        return when (val result = store.load()) {
            is SessionRestoreResult.Restored -> {
                if (!injector.isReady()) {
                    // 缺口 B 防线：gateway 未就绪时注入是空操作，绝不能对外表现为已登录。
                    // 只清内存副本与核心 token（密文保留，待 gateway 重试成功后可再次恢复），
                    // 落到 Rejected 让 UI 停在登录页并展示真实原因。
                    holder.clear()
                    runCatching { injector.clearToken() }
                    SessionRestoreOutcome.Rejected(
                        "核心网关（gateway）未就绪，登录态暂无法注入，请重试或重新登录",
                    )
                } else {
                    holder.set(result.credential)
                    injector.injectToken(result.credential.token)
                    SessionRestoreOutcome.Restored(result.credential)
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

    /** 登录成功后持久化；仅在加密落盘成功时更新内存与核心注入。 */
    fun saveAfterLogin(credential: SessionCredential): SessionSaveResult {
        val result = store.save(credential)
        if (result is SessionSaveResult.Saved) {
            holder.set(credential)
            injector.injectToken(credential.token)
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

    /** 密文被篡改 / 密钥失效 / Keystore 不可用：已降级未登录，[reason] 必须上报/展示。 */
    data class Rejected(val reason: String) : SessionRestoreOutcome
}
