package com.wxlike.mobile.core.session

/**
 * 进程内当前会话副本（内存态）。
 *
 * 与加密落盘的 [SessionStore] 配对：登录恢复/保存时写入，退出登录时与密文一起清除。
 * 进程被杀后内存自然消失，冷启动必须重新从 [SessionStore] 解密恢复，不依赖本类持久化。
 */
class SessionTokenHolder {

    @Volatile
    private var current: SessionCredential? = null

    fun set(credential: SessionCredential) {
        current = credential
    }

    fun get(): SessionCredential? = current

    fun token(): String? = current?.token

    fun clear() {
        current = null
    }
}

/**
 * 把恢复出的 token 注入核心的端口（生产实现 [com.wxlike.mobile.di.WxlikeTokenInjector]
 * 单核：WxlikeCore → Rust WxlikeClient.set_token）。
 *
 * 抽象成接口是为了让 [SessionRestoreCoordinator] 可在 JVM 单测中用内存替身验证
 * 「恢复 → 注入」「退出 → 清除」，不依赖 native 句柄。
 */
interface SessionTokenInjector {
    /** 登录态恢复后把 token 注入 WxlikeClient 进程内内存槽（set_token）。 */
    fun injectToken(token: String)

    /**
     * 恢复/刷新后的**完整凭证**注入核心（issue #685）。
     *
     * 默认实现只委托 [injectToken]（旧测试替身与仅支持 access 的实现无需改动）；
     * 生产实现 `WxlikeTokenInjector` 覆写为 FFI `set_session_credentials`，
     * 一次写齐 access/refresh/expires 三内存槽，使冷启动 access 过期时
     * `refresh_session()` 真正持有 refresh_token。
     */
    fun injectCredential(credential: SessionCredential) {
        injectToken(credential.token)
    }

    /** 退出登录 / 拒绝恢复时清除 WxlikeClient 内存 token（clear_token）。 */
    fun clearToken()

    /**
     * 注入通道是否真正就绪（生产实现 = 主通道 WxlikeCore 非 null）。
     *
     * 关键防线（issue #514 P0-1 假恢复）：主通道 WxlikeCore 打开失败被吞成 null 时，
     * [injectToken] 会变成空操作；此时恢复编排**不得**报 Restored，否则 UI 直接进会话列表
     * 却所有业务请求 401。默认 true 保证既有测试替身与不依赖核心的实现无需改动。
     */
    fun isReady(): Boolean = true
}
