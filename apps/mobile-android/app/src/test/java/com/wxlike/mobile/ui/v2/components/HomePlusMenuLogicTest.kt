package com.wxlike.mobile.ui.v2.components

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 首页“+”锚定菜单纯逻辑单测（无 Android/Compose 依赖，kotlinc + JUnit4 真跑）。
 * 覆盖：四行动作与顺序、路由解析、群聊阻塞、锚定定位夹紧与小三角边界。
 */
class HomePlusMenuLogicTest {

    @Test
    fun actions_fourRows_inOrderAndRoutes() {
        val actions = HomePlusMenuLogic.actions()
        assertEquals(
            listOf("发起群聊", "添加朋友", "扫一扫", "收付款"),
            actions.map { it.label },
        )
        assertEquals(
            listOf(null, "NEWFRIENDS", "SCAN", "PAY"),
            actions.map { it.route },
        )
    }

    @Test
    fun resolve_group_isBlockedWithMissingCapability() {
        val group = HomePlusMenuLogic.actions().first { it.key == HomePlusMenuLogic.KEY_GROUP }
        val outcome = HomePlusMenuLogic.resolve(group)
        assertTrue(outcome is HomeMenuOutcome.Blocked)
        val reason = (outcome as HomeMenuOutcome.Blocked).reason
        assertTrue("阻塞原因应说明缺 group.* 能力", reason.contains("group"))
    }

    @Test
    fun resolve_knownRoutes_navigate() {
        val actions = HomePlusMenuLogic.actions()
        assertEquals(
            HomeMenuOutcome.Navigate("NEWFRIENDS"),
            HomePlusMenuLogic.resolve(actions.first { it.key == HomePlusMenuLogic.KEY_ADD_FRIEND }),
        )
        assertEquals(
            HomeMenuOutcome.Navigate("SCAN"),
            HomePlusMenuLogic.resolve(actions.first { it.key == HomePlusMenuLogic.KEY_SCAN }),
        )
        assertEquals(
            HomeMenuOutcome.Navigate("PAY"),
            HomePlusMenuLogic.resolve(actions.first { it.key == HomePlusMenuLogic.KEY_PAY }),
        )
    }

    @Test
    fun clamp_positionInsideScreen() {
        val p = HomePlusMenuLogic.clampMenuPosition(
            anchorRightX = 300f,
            anchorCenterX = 282f,
            anchorTopY = 44f,
            menuWidth = 196f,
            menuHeight = 200f,
            screenWidth = 400f,
            screenHeight = 890f,
            gapBelowAnchor = 8f,
            margin = 12f,
            triangleHalfWidth = 5f,
        )
        assertEquals(104f, p.x, 0.01f)
        assertEquals(52f, p.y, 0.01f)
        assertTrue(p.triangleLeft >= 0f)
        assertTrue(p.triangleLeft <= 196f)
    }

    @Test
    fun clamp_rightOverflow_isClampedToMargin() {
        val p = HomePlusMenuLogic.clampMenuPosition(
            anchorRightX = 390f,
            anchorCenterX = 372f,
            anchorTopY = 44f,
            menuWidth = 196f,
            menuHeight = 200f,
            screenWidth = 400f,
            screenHeight = 890f,
            gapBelowAnchor = 8f,
            margin = 12f,
            triangleHalfWidth = 5f,
        )
        // rawX = 390 - 196 = 194；最大允许 x = 400 - 196 - 12 = 192。
        assertEquals(192f, p.x, 0.01f)
    }

    @Test
    fun clamp_bottomOverflow_isClampedToMargin() {
        val p = HomePlusMenuLogic.clampMenuPosition(
            anchorRightX = 300f,
            anchorCenterX = 282f,
            anchorTopY = 800f,
            menuWidth = 196f,
            menuHeight = 200f,
            screenWidth = 400f,
            screenHeight = 890f,
            gapBelowAnchor = 8f,
            margin = 12f,
            triangleHalfWidth = 5f,
        )
        // rawY = 800 + 8 = 808；最大允许 y = 890 - 200 - 12 = 678。
        assertEquals(678f, p.y, 0.01f)
    }

    @Test
    fun clamp_triangleAlwaysInsideMenu() {
        val anchors = listOf(
            Triple(300f, 282f, 44f),
            Triple(390f, 372f, 44f),
            Triple(20f, 30f, 800f),
        )
        anchors.forEach { (right, center, top) ->
            val p = HomePlusMenuLogic.clampMenuPosition(
                anchorRightX = right,
                anchorCenterX = center,
                anchorTopY = top,
                menuWidth = 196f,
                menuHeight = 200f,
                screenWidth = 400f,
                screenHeight = 890f,
                gapBelowAnchor = 8f,
                margin = 12f,
                triangleHalfWidth = 5f,
            )
            assertTrue("triangleLeft=${p.triangleLeft} 应在菜单内", p.triangleLeft >= 0f && p.triangleLeft <= 196f)
        }
    }
}
