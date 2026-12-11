package com.wxlike.mobile.core

/**
 * Q-23：cache-key 来源抽象（可替换的密钥存储端口）。
 *
 * 生产实现 [AndroidKeyStoreCacheKeyProvider] 用 AndroidKeyStore 内不可导出的
 * AES-256 主密钥包裹 32 字节 cache-key 并持久化；JVM 单元测试用内存替身覆盖
 * 密钥生成 / 读取 / hex 编码 / 注入参数，不依赖 Android 框架与 native 库。
 *
 * 契约：`contracts/mobile/ffi-binding.md` §6 第 7 条、`contracts/mobile/core-config.md` §3。
 */
interface KeyStoreProvider {
    /**
     * 返回 32 字节 cache-key；首次调用时生成并持久化，之后每次返回同一把。
     * 实现必须保证：返回值长度恒为 32 字节，且同一设备多次调用结果一致。
     */
    fun getOrCreateCacheKey(): ByteArray
}
