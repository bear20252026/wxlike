package com.wxlike.mobile

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.File

/**
 * 0.6.0 Task 5 生产诚实性守卫（纯 JVM 静态断言，不依赖 Android/native）。
 *
 * 1. 生产 Kotlin 代码禁止出现 WxMock / mockito / MockK / fixture / demo 等假数据入口
 *    （基线已清零，本测试防止回潮；测试目录本身不扫描）。
 * 2. 会话持久化闭环的关键接线必须真实存在（setToken 真调用、Keystore 加密、启动恢复、
 *    登录保存、退出清除），防止只改注释不改实现。
 * 3. 冻结延后项（音视频通话媒体面）必须走显式 Unavailable 占位，不得渲染半成品。
 */
class ProductionHonestyGuardTest {

    @Test
    fun productionKotlin_hasNoMockOrFixtureReferences() {
        val mainDir = locateMainJavaDir()
        val offenders = mutableListOf<String>()
        val forbidden = listOf(
            Regex("\\bWxMock\\b"),
            Regex("(?i)\\bmockito\\b"),
            Regex("(?i)\\bmockk\\b"),
            Regex("(?i)\\bfixture\\b"),
            Regex("(?i)\\bdemo\\b"),
        )
        mainDir.walkTopDown().filter { it.isFile && it.extension == "kt" }.forEach { file ->
            val text = file.readText()
            forbidden.forEach { regex ->
                if (regex.containsMatchIn(text)) {
                    offenders.add("${file.relativeTo(mainDir)} 命中 ${regex.pattern}")
                }
            }
        }
        assertTrue(
            "生产代码不得引用 WxMock/mock/fixture/demo 假数据：\n${offenders.joinToString("\n")}",
            offenders.isEmpty(),
        )
    }

    @Test
    fun sessionPersistence_wiredEndToEnd() {
        val mainDir = locateMainJavaDir()

        // Batch C（issue #528）：Android 单核收敛——CoreHandle/CoreGateway 第二内核已移除，
        // 唯一业务通道是 WxlikeCore（Rust WxlikeClient）。静态断言锁死，防止双核回潮。
        assertFalse(
            "CoreGateway.kt 必须已删除（Android 不再启动 CoreHandle 第二内核）",
            File(mainDir, "com/wxlike/mobile/core/CoreGateway.kt").exists(),
        )
        assertFalse(
            "ActionIds.kt（CoreHandle dispatch 缺口清单）随第二内核一并移除",
            File(mainDir, "com/wxlike/mobile/core/ActionIds.kt").exists(),
        )

        val container = read(mainDir, "di/AppContainer.kt")
        // B3 单路径：凭证只经 Rust `Secrets` seam（AndroidKeystoreSecretStore 回调）读写。
        assertTrue("AppContainer 必须注入 AndroidKeystoreSecretStore 回调", container.contains("AndroidKeystoreSecretStore"))
        assertTrue("AppContainer 冷启动必须走 Rust restore_session", container.contains("restoreSessionFromSecretsSync"))
        assertTrue("AppContainer 必须有登录后持久化入口", container.contains("persistSessionAfterLogin"))
        assertTrue("AppContainer 必须有退出清除入口", container.contains("logoutSession"))
        assertTrue("AppContainer 必须在启动时恢复会话", container.contains("restoreSession("))
        // 旧壳侧加密存储/恢复协调器/凭证编解码源文件必须物理删除，不得回潮。
        val sessionDir = File(mainDir, "com/wxlike/mobile/core/session")
        val legacySessionFiles = listOf(
            "EncryptedSession" + "Store.kt",
            "SessionRestore" + "Coordinator.kt",
            "SessionCredential" + "Codec.kt",
        )
        legacySessionFiles.forEach { name ->
            assertFalse("旧会话源文件必须删除：$name", File(sessionDir, name).exists())
        }
        // 双核回潮防线：不得再 import/启动第二内核或使用双通道注入器。
        assertFalse(
            "AppContainer 不得再 import CoreGateway",
            container.contains("import com.wxlike.mobile.core.CoreGateway"),
        )
        assertFalse("AppContainer 不得再调用 CoreGateway.open", container.contains("CoreGateway.open"))
        assertFalse("AppContainer 不得再使用 DualChannelTokenInjector", container.contains("DualChannelTokenInjector"))
        assertFalse("AppContainer 不得再启动 openGatewayWithRetry", container.contains("openGatewayWithRetry"))

        val login = read(mainDir, "ui/v2/pages/auth/LoginPageScreen.kt")
        assertTrue("登录成功必须调用持久化收口", login.contains("persistSessionAfterLogin"))

        val settings = read(mainDir, "ui/v2/pages/settings/SettingsPageScreen.kt")
        assertTrue("退出登录必须走容器完整清除", settings.contains("logoutSession"))
    }

    @Test
    fun frozenCallMedia_routedToExplicitUnavailable() {
        val mainDir = locateMainJavaDir()
        val nav = read(mainDir, "ui/v2/WxNav.kt")
        assertTrue("WxNav 必须引用统一 UnavailableScreen", nav.contains("UnavailableScreen"))
        // 两条通话路由（旧 CALL 与 CALL_V2）都不得再渲染 CallScreen 半成品。
        val callBranch = nav.substringAfter("WxPage.CALL ->", "");
        assertTrue("CALL 路由必须是 Unavailable", callBranch.contains("UnavailableScreen"))
        val callV2Branch = nav.substringAfter("WxPage.CALL_V2 ->", "")
        assertTrue("CALL_V2 路由必须是 Unavailable", callV2Branch.contains("UnavailableScreen"))
        assertFalse("WxNav 不得再渲染 CallScreen 半成品", nav.contains("CallScreen("))
    }

    private fun read(mainDir: File, relative: String): String {
        // mainDir = src/main/java；生产 Kotlin 均在 com/wxlike/mobile 包下。
        val file = File(mainDir, "com/wxlike/mobile/$relative")
        if (!file.exists()) fail("缺少生产文件：$relative（$mainDir）")
        return file.readText()
    }

    private fun locateMainJavaDir(): File {
        var dir: File = File(System.getProperty("user.dir") ?: ".")
        repeat(8) {
            val candidate = File(dir, "src/main/java")
            if (candidate.isDirectory) return candidate
            dir = dir.parentFile ?: return@repeat
        }
        error("找不到 src/main/java（user.dir=${System.getProperty("user.dir")}）")
    }
}
