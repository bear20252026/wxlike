package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxIconsV4
import com.wxlike.mobile.ui.v2.components.WxMemberGrid
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSettingsGroup
import com.wxlike.mobile.ui.v2.components.WxSettingsRow
import com.wxlike.mobile.ui.v2.components.WxSwitch

/**
 * v4 群聊信息（设计稿 03-群聊信息.png，400×890dp 画布）。
 *
 * 结构：导航栏（返回 + 居中「聊天信息(376)」+ 右侧搜索）→ 成员卡（WxMemberGrid 5 列 + 更多群成员）
 * → 群资料组（群聊名称/群二维码/群公告/备注）→ 查找聊天记录 → 群设置组（免打扰/置顶/保存通讯录/
 * 昵称/群管理）→ 投诉 → 退出群聊（红字，仅 toast，不伪造成功态）。
 *
 * 稿面仅可见到「消息免打扰」行顶部；置顶/保存到通讯录/我在本群的昵称/群管理/投诉/退出群聊
 * 按 v3 同族群聊信息页语义补齐（见汇报「稿面不可见、按语义补」清单）。
 */
@Composable
fun GroupInfoPage(nav: WxNav) {
    val toast = LocalWxToast.current

    WxScreen(bg = WxColor.pageBg) {
        WxNavBar(
            title = "聊天信息(376)",
            onBack = { nav.pop() },
            right = {
                Icon(
                    WxIconsV4.Nav.Search,
                    contentDescription = "搜索群成员",
                    tint = WxColor.ink,
                    modifier = Modifier
                        .size(GROUP_NAV_ICON)
                        .clickable { toast("搜索群成员 · 演示模式") },
                )
            },
        )

        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = GROUP_LIST_BOTTOM),
        ) {
            // 成员卡：5 列头像 + 末位「+」虚线格 + 居中「更多群成员 ⌄」
            item {
                WxMemberGrid(
                    members = GROUP_MEMBERS,
                    onAdd = { toast("添加群成员 · 演示模式") },
                    onMore = { toast("更多群成员 · 演示模式") },
                )
            }

            // 群资料组
            item {
                WxSettingsGroup {
                    WxSettingsRow(
                        label = "群聊名称",
                        value = GROUP_NAME,
                        onClick = { toast("修改群聊名称 · 演示模式") },
                    )
                    WxSettingsRow(
                        label = "群二维码",
                        trailing = {
                            Icon(
                                WxIconsV4.Nav.QrCode,
                                contentDescription = "群二维码",
                                tint = WxColor.value,
                                modifier = Modifier.size(GROUP_QR_ICON),
                            )
                        },
                        onClick = { toast("群二维码 · 演示模式") },
                    )
                    WxSettingsRow(
                        label = "群公告",
                        onClick = { toast("群公告 · 演示模式") },
                    )
                    WxSettingsRow(
                        label = "备注",
                        showDivider = false,
                        onClick = { toast("备注 · 演示模式") },
                    )
                }
            }

            // 查找聊天记录（真实路由）
            item {
                WxSettingsGroup {
                    WxSettingsRow(
                        label = "查找聊天记录",
                        showDivider = false,
                        onClick = { nav.push(WxPage.CHAT_HISTORY) },
                    )
                }
            }

            // 群设置组
            item {
                WxSettingsGroup {
                    WxSettingsRow(
                        label = "消息免打扰",
                        chevron = false,
                        trailing = { WxSwitch(checked = true, onCheckedChange = null) },
                    )
                    WxSettingsRow(
                        label = "置顶聊天",
                        chevron = false,
                        trailing = { WxSwitch(checked = false, onCheckedChange = null) },
                    )
                    WxSettingsRow(
                        label = "保存到通讯录",
                        onClick = { toast("保存到通讯录 · 演示模式") },
                    )
                    WxSettingsRow(
                        label = "我在本群的昵称",
                        onClick = { toast("我在本群的昵称 · 演示模式") },
                    )
                    WxSettingsRow(
                        label = "群管理",
                        showDivider = false,
                        onClick = { toast("群管理 · 演示模式") },
                    )
                }
            }

            // 投诉
            item {
                WxSettingsGroup {
                    WxSettingsRow(
                        label = "投诉",
                        showDivider = false,
                        onClick = { toast("投诉 · 演示模式") },
                    )
                }
            }

            // 退出群聊：红字行，写操作仅 toast，不伪造成功态
            item {
                WxSettingsGroup {
                    GroupExitRow(onClick = { toast("演示模式，未执行退出群聊") })
                }
            }
        }
    }
}

/** 退出群聊行：通栏白卡内居中红字 17sp，高 56dp。 */
@Composable
private fun GroupExitRow(onClick: () -> Unit) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(GROUP_ROW_H)
            .background(WxColor.card)
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = "退出群聊",
            fontSize = 17.sp,
            fontWeight = FontWeight.Normal,
            color = WxColor.red,
        )
    }
}

private val GROUP_NAV_ICON = 22.dp
private val GROUP_QR_ICON = 22.dp
private val GROUP_ROW_H = 56.dp
private val GROUP_LIST_BOTTOM = 16.dp
private const val GROUP_NAME = "PPT夜校培训班"

/** 稿面 03 可见的 19 名成员（第 5 行仅 4 人，末位为「+」添加格）；名称按稿面截断形态给出。 */
private val GROUP_MEMBERS: List<String> = listOf(
    "Willa", "PPT夜…", "PPT夜…", "罗汀", "双创部…",
    "药护2…", "怀", "药护2…", "药护2…", "药护全…",
    "药护2…", "药护2…", "药护2…", "药护2…", "药护2…",
    "26药…", "药护田…", "醒", "药护公…",
)
