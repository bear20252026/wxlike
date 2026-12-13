package com.wxlike.mobile.ui.v2.components

/**
 * 首页右上角“+”锚定菜单的纯逻辑层（无 Android / Compose 依赖，便于 JUnit4 单测）。
 *
 * 边界：菜单 UI 在 [HomePlusMenu]（Composable），本文件只负责
 *  - 四个动作的静态模型与顺序；
 *  - 点击动作 → 导航路由 / 阻塞原因的判定；
 *  - 锚定菜单在屏幕内的定位夹紧（防止溢出）。
 *
 * 路由名与 `WxPage` 枚举一一对应（NEWFRIENDS / SCAN / PAY），由 ChatsPage 映射到 `nav.push`；
 * “发起群聊”当前没有真实 group.* 能力，返回 Blocked 原因，不伪造群创建。
 */
data class HomeMenuAction(
    val key: String,
    val label: String,
    /** 命中的 WxPage 路由名；null 表示当前无真实能力（走 [blockedReason]）。 */
    val route: String? = null,
    val blockedReason: String? = null,
)

/** 点击菜单动作后的结果：要么导航到既有路由，要么给出明确阻塞原因。 */
sealed interface HomeMenuOutcome {
    data class Navigate(val route: String) : HomeMenuOutcome
    data class Blocked(val reason: String) : HomeMenuOutcome
}

object HomePlusMenuLogic {

    const val KEY_GROUP = "group"
    const val KEY_ADD_FRIEND = "add_friend"
    const val KEY_SCAN = "scan"
    const val KEY_PAY = "pay"

    /** 菜单四行，顺序即展示顺序（发起群聊 / 添加朋友 / 扫一扫 / 收付款）。 */
    fun actions(): List<HomeMenuAction> = listOf(
        HomeMenuAction(
            key = KEY_GROUP,
            label = "发起群聊",
            route = null,
            blockedReason = "发起群聊未接入：FFI 无 group.* 方法，服务端无群创建/群路由，不伪造群创建。",
        ),
        HomeMenuAction(key = KEY_ADD_FRIEND, label = "添加朋友", route = "NEWFRIENDS"),
        HomeMenuAction(key = KEY_SCAN, label = "扫一扫", route = "SCAN"),
        HomeMenuAction(key = KEY_PAY, label = "收付款", route = "PAY"),
    )

    /** 把一个菜单动作解析为导航或阻塞结果（纯函数）。 */
    fun resolve(action: HomeMenuAction): HomeMenuOutcome =
        if (!action.route.isNullOrBlank()) {
            HomeMenuOutcome.Navigate(action.route!!)
        } else {
            HomeMenuOutcome.Blocked(action.blockedReason ?: "该功能暂未接入")
        }

    /**
     * 锚定菜单定位：以“+”按钮右缘/中心为锚点计算菜单左上角与小三角位置，并夹紧在屏幕内。
     * 所有坐标单位为 px（Compose 层把 dp 转 px 后传入）。
     *
     * @param anchorRightX “+”按钮右缘 x
     * @param anchorCenterX “+”按钮中心 x（用于小三角指向）
     * @param anchorTopY “+”按钮顶缘 y
     * @param menuWidth / menuHeight 菜单尺寸
     * @param screenWidth / screenHeight 屏幕尺寸
     * @param gapBelowAnchor 菜单顶部与按钮底部的间距
     * @param margin 距屏幕边缘最小留白
     * @param triangleHalfWidth 小三角半宽
     */
    fun clampMenuPosition(
        anchorRightX: Float,
        anchorCenterX: Float,
        anchorTopY: Float,
        menuWidth: Float,
        menuHeight: Float,
        screenWidth: Float,
        screenHeight: Float,
        gapBelowAnchor: Float,
        margin: Float,
        triangleHalfWidth: Float,
    ): MenuPosition {
        val maxX = (screenWidth - menuWidth - margin).coerceAtLeast(margin)
        val rawX = anchorRightX - menuWidth
        val x = rawX.coerceIn(margin, maxX)

        val maxY = (screenHeight - menuHeight - margin).coerceAtLeast(margin)
        val rawY = anchorTopY + gapBelowAnchor
        val y = rawY.coerceIn(margin, maxY)

        // 小三角中心相对菜单左缘的位置，夹在菜单内部，避免贴边/溢出。
        val triangleCenterInMenu = (anchorCenterX - x)
            .coerceIn(triangleHalfWidth + 4f, menuWidth - triangleHalfWidth - 4f)
        val triangleLeft = triangleCenterInMenu - triangleHalfWidth

        return MenuPosition(x = x, y = y, triangleLeft = triangleLeft)
    }
}

/** 菜单定位结果（px）。 */
data class MenuPosition(
    val x: Float,
    val y: Float,
    val triangleLeft: Float,
)
