package com.wxlike.mobile.core

/**
 * Q-23：把 cache-key 以 hex 注入 FFI `CoreHandle.open_with_secrets` 的**纯逻辑编排**。
 *
 * 不依赖 Android API、不直接触碰 native 句柄：密钥来源走 [KeyStoreProvider]，
 * 真正的 FFI 构造走 [opener]（生产侧传 `CoreHandle.openWithSecrets`，JVM 单测传
 * 记录参数的替身）。这样"生成/读取 → 长度校验 → hex 编码 → secrets_json 组装 →
 * 调用参数正确"整条链路都能在本地 JVM 单测里验证。
 *
 * 注入后 FFI 走内存后端 `MemSecrets`，**不落盘 `secrets.tsv`**；Android 生产路径
 * 不再调用明文构造器 `CoreHandle.open`（见 [CoreGateway.open]）。
 */
object SecretsInjection {

    /** secrets_json 中 cache-key 的扁平字段名（与 FFI `MemSecrets` 消费侧一致）。 */
    const val CACHE_KEY_NAME = "cache-key"

    /** FFI 要求 cache-key 为 32 字节（256 bit），hex 编码后 64 个小写字符。 */
    const val CACHE_KEY_BYTES = 32

    private val HEX_CHARS = "0123456789abcdef".toCharArray()

    /** 字节数组 → 小写 hex（无分隔符、无前导 0x）。 */
    fun encodeHex(bytes: ByteArray): String {
        val out = StringBuilder(bytes.size * 2)
        for (b in bytes) {
            val v = b.toInt() and 0xFF
            out.append(HEX_CHARS[v ushr 4])
            out.append(HEX_CHARS[v and 0x0F])
        }
        return out.toString()
    }

    /**
     * 组装 `open_with_secrets` 的 secrets_json：`{"cache-key":"<64 hex>"}`。
     *
     * cache-key hex 只含 `[0-9a-f]`，无引号/反斜杠/控制字符，手工拼装即合法 JSON，
     * 也避免 JVM 单测运行时依赖 android.jar 里的 `org.json` 桩。
     */
    fun buildSecretsJson(cacheKeyHex: String): String =
        "{\"$CACHE_KEY_NAME\":\"$cacheKeyHex\"}"

    /**
     * 取密钥 → 校验长度 → hex 编码 → 组装 secrets_json → 调 [opener]。
     *
     * @param configJson 与 `CoreHandle.open` 相同的 config JSON（base_url/data_dir）。
     * @param provider cache-key 来源（生产为 AndroidKeyStore 包裹实现，测试为内存替身）。
     * @param opener 实际打开核心的函数；生产侧返回 `CoreHandle`，测试可返回任意替身。
     * @return [opener] 的返回值（生产为已打开的 `CoreHandle`）。
     * @throws IllegalArgumentException cache-key 长度不是 32 字节（调用方 bug / 存储损坏）。
     */
    fun <H> openWithInjectedSecrets(
        configJson: String,
        provider: KeyStoreProvider,
        opener: (configJson: String, secretsJson: String) -> H,
    ): H {
        val cacheKey = provider.getOrCreateCacheKey()
        require(cacheKey.size == CACHE_KEY_BYTES) {
            "cache-key 必须为 $CACHE_KEY_BYTES 字节，实际 ${cacheKey.size} 字节"
        }
        val secretsJson = buildSecretsJson(encodeHex(cacheKey))
        return opener(configJson, secretsJson)
    }
}
