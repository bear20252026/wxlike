package com.wxlike.mobile.core.session

/**
 * 进程内当前会话副本（内存态）。
 *
 * 与 OS 密钥端口（Rust `Secrets` seam → [AndroidKeystoreSecretStore]）配对：恢复/登录/
 * 刷新成功时写入，退出登录时与 Rust 内存 token 一起清除。进程被杀后内存自然消失，
 * 冷启动由 Rust 状态机从 OS 密钥重新恢复，不依赖本类持久化。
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
