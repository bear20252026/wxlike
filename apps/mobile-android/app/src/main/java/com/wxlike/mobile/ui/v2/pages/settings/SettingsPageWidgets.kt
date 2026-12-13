package com.wxlike.mobile.ui.v2.pages.settings

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.navigation.WxDestination
import com.wxlike.mobile.ui.v2.components.WxCardGroup
import com.wxlike.mobile.ui.v2.components.WxCell

/**
 * 设置页四组白卡（B-2 从 拆分前的合集文件 拆出）。
 * 本文件只放 Composable 子组件；导航跳转统一走 [WxNav.push] + [WxDestination]，落地页面与语义不变。
 * 连接与同步组的副文案/回调由 Screen 经 [SettingsPageLogic] 派生后传入。
 */

/** 「账号」组：个人资料 / 账号安全 / 个人信息与权限。 */
@Composable
internal fun SettingsAccountCard(nav: WxNav) {
    WxCardGroup {
        WxCell("个人资料", onClick = { nav.push(WxDestination.MeProfileEdit) })
        WxCell("账号安全", onClick = { nav.push(WxDestination.AccountSecurity) })
        WxCell("个人信息与权限", onClick = { nav.push(WxDestination.PrivacyPermissions) })
    }
}

/** 「通用」组：通知 / 界面与显示 / 朋友权限 / 存储空间 / 更多 / 其他功能。 */
@Composable
internal fun SettingsGeneralCard(nav: WxNav) {
    WxCardGroup {
        WxCell("通知", onClick = { nav.push(WxDestination.NotificationSettings) })
        WxCell("界面与显示", onClick = { nav.push(WxDestination.DisplaySettings) })
        WxCell("朋友权限", onClick = { nav.push(WxDestination.FriendPermissions) })
        WxCell("存储空间", onClick = { nav.push(WxDestination.Storage) })
        WxCell("更多", onClick = { nav.push(WxDestination.MoreSettings) })
        WxCell("其他功能", onClick = { nav.push(WxDestination.SettingsOther) })
    }
}

/** 「功能」组：聊天 / 音视频通话 / 聊天记录管理 / 支付消息 / 插件功能 / 版本与接入状态。 */
@Composable
internal fun SettingsFunctionCard(
    nav: WxNav,
    onPluginClick: () -> Unit,
    onMatrixClick: () -> Unit,
) {
    WxCardGroup {
        WxCell("聊天", onClick = { nav.push(WxDestination.ChatSettings) })
        WxCell("音视频通话", onClick = { nav.push(WxDestination.AvCallSettings) })
        WxCell("聊天记录管理", onClick = { nav.push(WxDestination.ChatHistory) })
        WxCell("支付消息", onClick = { nav.push(WxDestination.PayChat) })
        WxCell("插件功能", onClick = onPluginClick)
        WxCell("版本与接入状态", onClick = onMatrixClick)
    }
}

/** 「连接与同步」组：服务器地址 / 连接状态 / 发件箱 / 立即补发 / 登出错误 / 退出登录。 */
@Composable
internal fun SettingsConnectionCard(
    baseUrl: String,
    connectionLabel: String,
    outboxSublabel: String,
    flushSublabel: String,
    logoutError: String?,
    loggingOut: Boolean,
    onRefreshOutbox: () -> Unit,
    onFlush: () -> Unit,
    onLogout: () -> Unit,
) {
    WxCardGroup {
        WxCell(
            label = "服务器地址",
            sublabel = serverAddressSublabel(baseUrl),
            showChevron = false,
            onClick = null,
        )
        WxCell(
            label = "连接状态",
            sublabel = connectionLabel,
            showChevron = false,
            onClick = null,
        )
        WxCell(
            label = "发件箱",
            sublabel = outboxSublabel,
            onClick = { onRefreshOutbox() },
        )
        WxCell(
            label = "立即补发",
            sublabel = flushSublabel,
            onClick = { onFlush() },
        )
        if (logoutError != null) {
            WxCell(
                label = "登出错误",
                sublabel = logoutError,
                showChevron = false,
                onClick = null,
            )
        }
        WxCell(
            label = "退出登录",
            sublabel = logoutSublabel(loggingOut),
            onClick = { if (!loggingOut) onLogout() },
        )
    }
}
