package com.wxlike.mobile.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * Q-23 回归测试：Android 壳的 cache-key 注入编排（纯 JVM，不依赖 AndroidKeyStore/native）。
 *
 * AndroidKeyStore 真机路径（[AndroidKeyStoreCacheKeyProvider]）在 Linux 云主机无法运行，
 * 其密钥生成/加解密/持久化如实标 NOT_IMPLEMENTED；这里用内存 [FakeKeyStoreProvider]
 * 覆盖密钥生成/读取、hex 编码、secrets_json 组装与 opener 调用参数正确。
 */
class SecretsInjectionTest {

    /** 内存替身：模拟"首次读取缺失 → 生成并持久化，之后读取同一把"。 */
    private class FakeKeyStoreProvider : KeyStoreProvider {
        var getOrCreateCalls = 0
        var generates = 0
        internal var stored: ByteArray? = null

        override fun getOrCreateCacheKey(): ByteArray {
            getOrCreateCalls++
            stored?.let { return it }
            generates++
            // 确定性 32 字节：0x01..0x20
            val key = ByteArray(32) { (it + 1).toByte() }
            stored = key
            return key
        }
    }

    @Test
    fun encodeHex_knownVector_lowercase() {
        val bytes = ByteArray(16) { it.toByte() } // 00..0f
        assertEquals(
            "000102030405060708090a0b0c0d0e0f",
            SecretsInjection.encodeHex(bytes),
        )
    }

    @Test
    fun encodeHex_empty() {
        assertEquals("", SecretsInjection.encodeHex(ByteArray(0)))
    }

    @Test
    fun buildSecretsJson_hasSingleCacheKeyHex() {
        val hex = "0123456789abcdef".repeat(4) // 64 字符
        val json = SecretsInjection.buildSecretsJson(hex)
        assertEquals("{\"cache-key\":\"$hex\"}", json)
    }

    @Test
    fun openWithInjectedSecrets_passesConfigAndSecrets_andReturnsOpenerResult() {
        val provider = FakeKeyStoreProvider()
        var receivedConfig: String? = null
        var receivedSecrets: String? = null

        val result = SecretsInjection.openWithInjectedSecrets("cfg-json", provider) { cfg, secrets ->
            receivedConfig = cfg
            receivedSecrets = secrets
            "fake-handle"
        }

        assertEquals("fake-handle", result)
        assertEquals("cfg-json", receivedConfig)
        val expectedHex = SecretsInjection.encodeHex(provider.stored!!)
        assertEquals(64, expectedHex.length)
        assertEquals(
            "{\"cache-key\":\"$expectedHex\"}",
            receivedSecrets,
        )
    }

    @Test
    fun openWithInjectedSecrets_generatesOnceAndReusesOnSecondCall() {
        val provider = FakeKeyStoreProvider()
        val seenSecrets = mutableListOf<String>()

        SecretsInjection.openWithInjectedSecrets("cfg", provider) { _, secrets ->
            seenSecrets.add(secrets)
            "h1"
        }
        SecretsInjection.openWithInjectedSecrets("cfg", provider) { _, secrets ->
            seenSecrets.add(secrets)
            "h2"
        }

        assertEquals(2, provider.getOrCreateCalls)
        assertEquals(
            "首次缺失才生成，第二次必须读持久化的同一把 cache-key",
            1,
            provider.generates,
        )
        assertEquals(2, seenSecrets.size)
        assertEquals(
            "两次注入的 cache-key hex 必须一致（重启后可解密）",
            seenSecrets[0],
            seenSecrets[1],
        )
    }

    @Test
    fun openWithInjectedSecrets_rejectsWrongLengthWithoutCallingOpener() {
        val bad = object : KeyStoreProvider {
            override fun getOrCreateCacheKey(): ByteArray = ByteArray(16)
        }
        var openerCalled = false

        val ex = assertThrows(IllegalArgumentException::class.java) {
            SecretsInjection.openWithInjectedSecrets("cfg", bad) { _, _ ->
                openerCalled = true
                "h"
            }
        }
        assertTrue(ex.message!!.contains("32"))
        assertFalse("长度非法时不得调用 FFI opener", openerCalled)
    }

    @Test
    fun injectedHex_isLowercase64Chars() {
        val provider = FakeKeyStoreProvider()
        SecretsInjection.openWithInjectedSecrets("cfg", provider) { _, secrets ->
            val hex = secrets.removePrefix("{\"cache-key\":\"").removeSuffix("\"}")
            assertTrue(hex.matches(Regex("[0-9a-f]{64}")))
            "h"
        }
    }

    @Test
    fun productionShell_neverCallsPlaintextOpen_andWiresKeystoreProvider() {
        // 静态回归：壳入口必须走 openWithSecrets 注入，且 AppContainer 必须接 Keystore provider。
        val gatewaySrc = locateMainSource("CoreGateway.kt").readText()
        assertTrue("CoreGateway 必须调用 openWithSecrets", gatewaySrc.contains("openWithSecrets"))
        assertFalse(
            "CoreGateway 不得再调用明文 CoreHandle.open(（Q-23）",
            gatewaySrc.contains("CoreHandle.open("),
        )
        assertTrue(
            "CoreGateway.open 必须要求 KeyStoreProvider 参数",
            gatewaySrc.contains("cacheKeyProvider: KeyStoreProvider"),
        )

        val containerSrc = locateMainSource("AppContainer.kt").readText()
        assertTrue(
            "AppContainer 必须注入 AndroidKeyStoreCacheKeyProvider",
            containerSrc.contains("AndroidKeyStoreCacheKeyProvider(appContext)"),
        )
    }

    /** Gradle 单测工作目录通常是 app/ 模块目录；向上查找 app/src/main/java 下的目标文件。 */
    private fun locateMainSource(fileName: String): File {
        var dir: File = File(System.getProperty("user.dir") ?: ".")
        repeat(6) {
            val found = File(dir, "src/main/java").walkTopDown().firstOrNull { it.name == fileName }
            if (found != null) return found
            dir = dir.parentFile ?: return@repeat
        }
        error("找不到 $fileName（user.dir=${System.getProperty("user.dir")}）")
    }
}
