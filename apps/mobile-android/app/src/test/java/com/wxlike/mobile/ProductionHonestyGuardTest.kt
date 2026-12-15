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
        val coreGateway = read(mainDir, "core/CoreGateway.kt")
        assertTrue("CoreGateway 必须暴露 setToken", coreGateway.contains("fun setToken("))
        assertTrue("CoreGateway.setToken 必须真调 handle.setToken", coreGateway.contains("handle.setToken("))
        assertTrue("CoreGateway 必须暴露 clearToken", coreGateway.contains("fun clearToken("))

        val container = read(mainDir, "di/AppContainer.kt")
        assertTrue("AppContainer 必须接 AndroidKeyStore 加密存储", container.contains("AndroidKeyStoreSessionCipher"))
        assertTrue("AppContainer 必须用 SessionRestoreCoordinator 恢复", container.contains("SessionRestoreCoordinator"))
        assertTrue("AppContainer 必须有登录后持久化入口", container.contains("persistSessionAfterLogin"))
        assertTrue("AppContainer 必须有退出清除入口", container.contains("logoutSession"))
        assertTrue("AppContainer 必须在启动时恢复会话", container.contains("restoreSession("))

        val login = read(mainDir, "ui/v2/pages/auth/LoginPageScreen.kt")
        assertTrue("登录成功必须调用持久化收口", login.contains("persistSessionAfterLogin"))

        val settings = read(mainDir, "ui/v2/pages/settings/SettingsPageScreen.kt")
        assertTrue("退出登录必须走容器完整清除", settings.contains("logoutSession"))

        val actionIds = read(mainDir, "core/ActionIds.kt")
        assertTrue("ActionIds 注释必须反映 set_token 已导出", actionIds.contains("set_token/clear_token 已导出"))
        assertTrue("ActionIds 必须写明真实注入点", actionIds.contains("CoreGateway.setToken"))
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
