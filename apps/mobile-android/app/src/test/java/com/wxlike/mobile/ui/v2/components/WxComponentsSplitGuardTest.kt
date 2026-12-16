package com.wxlike.mobile.ui.v2.components

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * WxComponents.kt 拆分结构守卫（issue #528 Batch C3，纯 JVM 源码文本断言，不依赖 Android/Compose）。
 *
 * 锁定：
 *  1. 旧的单文件 WxComponents.kt 已删除，8 个按组件类型拆分的同包文件存在且每个 ≤300 行；
 *  2. 全部 public 顶层组件声明按实际拆分落点仍可见（签名/可见性不变，调用方零破坏）；
 *  3. 两个文件级 private 辅助声明（WxTabSpec / WxBrandBubble）与 WxTabBar 内聚在 TabBar.kt；
 *  4. 拆分文件保持同一 package，且不存在 WxComponentsKt 文件门面引用（同包顶层声明直接可见）。
 */
class WxComponentsSplitGuardTest {

    @Test
    fun eightComponentFiles_exist_andEachAtMost300Lines_andOldFileRemoved() {
        val compDir = componentsDir()
        val expected = listOf(
            "WxScaffold.kt",
            "TopBar.kt",
            "ListRows.kt",
            "Inputs.kt",
            "Badges.kt",
            "Controls.kt",
            "TabBar.kt",
            "Dialogs.kt",
        )
        expected.forEach { name ->
            val file = File(compDir, name)
            assertTrue("缺少拆分组件文件：$name", file.exists())
            val lines = file.readLines().size
            assertTrue("$name 必须 ≤300 行（实际 $lines）", lines <= 300)
            assertTrue("$name 不应为空", file.readText().isNotBlank())
        }

        assertFalse(
            "旧的 WxComponents.kt 必须删除（已按组件类型拆分）",
            File(compDir, "WxComponents.kt").exists(),
        )
    }

    @Test
    fun keyDeclarations_remainVisible_inExpectedFiles() {
        val compDir = componentsDir()
        // 文件名 -> 该文件必须保留的 public 顶层声明（WxBadge 两个重载按名字计一次）。
        val expected = mapOf(
            "WxScaffold.kt" to listOf(
                "WxScreen", "WxDarkScreen", "WxCardGroup", "WxCard", "WxStubPage",
            ),
            "TopBar.kt" to listOf(
                "WxIconBtn", "WxTopBar", "WxHomeTopBar",
            ),
            "ListRows.kt" to listOf(
                "WxCell", "WxDivider", "WxSectionLabel", "WxSectionBand",
            ),
            "Inputs.kt" to listOf(
                "WxSearchBar", "WxSearchInput", "WxSearchField", "WxTextField", "WxSwitch",
            ),
            "Badges.kt" to listOf(
                "WxAvatar", "WxBadge", "WxDot", "WxTile", "WxIconSquare",
                "WxLineIcon", "WxPhoto", "WxPlaceholder",
            ),
            "Controls.kt" to listOf(
                "WxPrimaryButton", "WxOutlineButton", "WxStateBanner", "WxBannerTone", "WxEmpty",
            ),
            "TabBar.kt" to listOf(
                "WxTabBar",
            ),
            "Dialogs.kt" to listOf(
                "LocalWxToast", "WxToastHost", "WxSheet", "WxScrim",
            ),
        )

        expected.forEach { (fileName, names) ->
            val source = File(compDir, fileName).readText()
            names.forEach { name ->
                assertTrue(
                    "$fileName 必须保留顶层声明 $name（签名/可见性不变）",
                    hasDeclaration(source, name),
                )
            }
        }
    }

    @Test
    fun privateTabHelpers_stayCohesiveInTabBar() {
        val compDir = componentsDir()
        val tabBar = File(compDir, "TabBar.kt").readText()
        assertTrue("WxTabSpec 为文件级 private，必须与 WxTabBar 同文件", tabBar.contains("private data class WxTabSpec"))
        assertTrue("WxBrandBubble 为文件级 private，必须与 WxTabBar 同文件", tabBar.contains("private fun WxBrandBubble"))

        val others = listOf(
            "WxScaffold.kt", "TopBar.kt", "ListRows.kt", "Inputs.kt",
            "Badges.kt", "Controls.kt", "Dialogs.kt",
        )
        others.forEach { name ->
            val source = File(compDir, name).readText()
            assertFalse("$name 不得引用 TabBar 私有 WxTabSpec", source.contains("WxTabSpec"))
            assertFalse("$name 不得引用 TabBar 私有 WxBrandBubble", source.contains("WxBrandBubble"))
        }
    }

    @Test
    fun allSplitFiles_shareSamePackage_andNoFileFacade() {
        val compDir = componentsDir()
        val files = listOf(
            "WxScaffold.kt", "TopBar.kt", "ListRows.kt", "Inputs.kt",
            "Badges.kt", "Controls.kt", "TabBar.kt", "Dialogs.kt",
        )
        files.forEach { name ->
            val source = File(compDir, name).readText()
            assertTrue(
                "$name 必须保持同一 package（同包顶层声明可直接引用，调用方零改动）",
                source.contains("package com.wxlike.mobile.ui.v2.components"),
            )
            assertFalse("$name 不得出现 WxComponentsKt 文件门面引用", source.contains("WxComponentsKt"))
        }
    }

    private fun hasDeclaration(source: String, name: String): Boolean =
        Regex("\\b(?:fun|val|var|class|object|interface)\\s+" + Regex.escape(name) + "\\b")
            .containsMatchIn(source)

    private fun componentsDir(): File {
        val mainDir = locateMainJavaDir()
        return File(mainDir, "com/wxlike/mobile/ui/v2/components")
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
