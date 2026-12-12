package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxSheet

/**
 * 页面级真实度矩阵（任务要求重写 PagesD 旧 REAL/PARTIAL/DEMO 自述表）。
 *
 * 分类口径（与 artifacts/agent-reports/android-report.md 一致）：
 * - REAL：主数据/写操作经 CoreRepository 的 45 个类型化 FFI 方法接通，且具备加载/空/错误三态，错误透出真实 code/message。
 * - PARTIAL：仅有局部真实接线（头部/部分字段/导航壳/少量动作），主域或多数入口仍 BLOCKED。
 * - BLOCKED：FFI 无方法 / 服务端无路由 / 无媒体平面，页面渲染 WxBlockedScreen 或保留交接入口，不渲染伪造条目。
 *
 * 每行 evidence 为当前工作树可抽查的 `文件:行号`（页面 Composable 声明行 + 关键接线行）。
 * 扫码/同步代理接管项在 detail 中以「交接」标注，本轮未改其实现，状态一律 BLOCKED，不记 REAL/PARTIAL。
 */
internal data class IntegrationRow(
    val title: String,
    val status: String, // REAL / PARTIAL / BLOCKED
    val evidence: String,
    val detail: String,
    val handoff: Boolean = false,
)

/** 扫码/同步代理交接项的固定原因（任务指定原文，禁止改写）。 */
internal const val HANDOFF_REASON =
    "由扫码/同步代理接管，缺 FFI scanText/scanImageBase64/scanConfirm/qrEncode 与真机相机验证"

internal val integrationMatrix: List<IntegrationRow> = listOf(
    // —— REAL（5）——
    IntegrationRow(
        "会话列表", "REAL",
        "ChatsPage.kt:68；conversations() ChatsPage.kt:84；三态 resolveChatsUiState ChatsPage.kt:230；核心未就绪 ChatsPage.kt:287",
        "会话列表/未读/连接态来自 CoreRepository.conversations()；加载/空/错误三态齐全，repo 为空显示核心未就绪而非演示列表。",
    ),
    IntegrationRow(
        "聊天详情", "REAL",
        "PagesA.kt:94；markRead PagesA.kt:138、history PagesA.kt:139；sendText PagesA.kt:188；sendImage PagesA.kt:243；错误态 PagesA.kt:370,438",
        "历史消息、已读、文本/图片发送、outbox 重试均走 FFI；历史加载失败显示真实错误与重试；无演示消息/伪造群系统流。",
    ),
    IntegrationRow(
        "通讯录", "REAL",
        "PagesA.kt:968；friends() PagesA.kt:980；profile() PagesA.kt:982",
        "好友列表来自 CoreRepository.friends()，具备加载/空/错误三态（P0 已完成，本轮保持）。",
    ),
    IntegrationRow(
        "好友资料", "REAL",
        "PagesA.kt:1150；profile() PagesA.kt:1161；好友申请 create",
        "按 uid 拉真实 profile，可发起好友申请；无演示联系人。",
    ),
    IntegrationRow(
        "新的朋友", "REAL",
        "PagesA.kt:1304；friendRequestsIncoming PagesA.kt:1334；accept/decline",
        "incoming/outgoing 申请与接受/拒绝走 FFI，操作失败透出错误，不做假成功。",
    ),

    // —— PARTIAL（4）——
    IntegrationRow(
        "发现", "PARTIAL",
        "PagesB.kt:51",
        "纯导航枢纽（无数据通道），点击跳转真实路由；其目的地绝大多数为 BLOCKED，故不记 REAL。",
    ),
    IntegrationRow(
        "我", "PARTIAL",
        "MePage.kt:54；me() MePage.kt:117；右上角二维码入口 MePage.kt:183",
        "头部昵称/ID 来自 me() 并透出加载/错误；服务/收藏/动态/作品/小店/表情等行跳转 BLOCKED 页。" +
            "右上角“我的二维码”入口按交接保留未改，其入口状态见下方【交接】行。",
    ),
    IntegrationRow(
        "设置", "PARTIAL",
        "PagesD.kt:921；liveState PagesD.kt:930；outboxStatus PagesD.kt:951；flushOutbox PagesD.kt:966；logout PagesD.kt:984；状态 Sheet PagesD.kt:1087",
        "登出、服务器地址只读、连接态、发件箱状态与手动补发为真实动作；其余二级设置页均 BLOCKED。",
    ),
    IntegrationRow(
        "个人资料编辑", "PARTIAL",
        "ProfileEditPage.kt:50；me() ProfileEditPage.kt:68；updateProfile ProfileEditPage.kt:87；二维码行 ProfileEditPage.kt:180",
        "名字/签名经 updateProfile 真实保存并显示错误；头像上传、性别/地区/手机号、铃声、地址无通道，诚实标注未接入。" +
            "“我的二维码”行按交接保留未改，其入口状态见下方【交接】行。",
    ),

    // —— BLOCKED：扫码/同步代理交接项（本轮未改实现，禁止记 REAL/PARTIAL）——
    IntegrationRow(
        "登录（扫码登录二维码与扫码登录流程）", "BLOCKED",
        "PagesD.kt:91；二维码调用 PagesD.kt:546；wxQrMatrix PagesD.kt:694；WxQrPlaceholder PagesD.kt:726；qrCreate PagesD.kt:235",
        "【交接】" + HANDOFF_REASON + "。本轮保持 WxQrPlaceholder 生成与扫码登录流程原样，未改登录流程；" +
            "短信/账号密码链路虽已接 CoreRepository（loginSmsChallenge PagesD.kt:183、loginSmsVerify PagesD.kt:215、login PagesD.kt:259），" +
            "但本页含交接的扫码登录流程，按交接口径整页标 BLOCKED，不记 REAL/PARTIAL。",
        handoff = true,
    ),
    IntegrationRow(
        "扫一扫", "BLOCKED",
        "PagesC.kt:78；ScanFrame PagesC.kt:139；ScanAction PagesC.kt:162",
        "【交接】" + HANDOFF_REASON + "；本轮按交接从 HEAD 逐字恢复 ScanPage（取景/手电筒/相册），未改其实现。",
        handoff = true,
    ),
    IntegrationRow(
        "我的二维码（名片码）", "BLOCKED",
        "PagesD.kt:781；me() PagesD.kt:789；二维码灰块 PagesD.kt:813",
        "【交接】" + HANDOFF_REASON + "；本轮仅把昵称/ID 从已删除演示对象改为真实 me()，二维码灰块与“保存图片”入口保持原样。",
        handoff = true,
    ),
    IntegrationRow(
        "【交接】我页·右上角“我的二维码”入口", "BLOCKED",
        "MePage.kt:183",
        "【交接】" + HANDOFF_REASON + "；入口与点击 toast 保持 HEAD 原样，未删除、未改实现。",
        handoff = true,
    ),
    IntegrationRow(
        "【交接】个人资料编辑·“我的二维码”入口", "BLOCKED",
        "ProfileEditPage.kt:180",
        "【交接】" + HANDOFF_REASON + "；入口与点击 toast 保持原样，未删除、未改实现。",
        handoff = true,
    ),
    IntegrationRow(
        "【交接】群聊信息·群二维码入口", "BLOCKED",
        "GroupInfoPage.kt:12；blockedRows 群二维码 GroupInfoPage.kt:19",
        "【交接】" + HANDOFF_REASON + "；群二维码入口在重写中保留为只读 blockedRows 一行，未删除、未改实现。",
        handoff = true,
    ),

    // —— BLOCKED：其余无真实通道的页面（28）——
    IntegrationRow(
        "朋友圈（动态）", "BLOCKED", "PagesB.kt:232",
        "FFI 无 moment.* 方法；服务端无 moment 路由；无图片/视频媒体平面。不渲染伪造动态，点赞/评论/发布禁用。",
    ),
    IntegrationRow(
        "视频号（短视频）", "BLOCKED", "PagesB.kt:253",
        "FFI 无 video.feed/channels.*；服务端无视频号路由；无视频媒体平面与播放管线。",
    ),
    IntegrationRow(
        "订阅号", "BLOCKED", "PagesB.kt:273",
        "FFI 无 official/article.*；服务端无订阅号/文章路由；无图文媒体平面。",
    ),
    IntegrationRow(
        "小程序", "BLOCKED", "PagesC.kt:46",
        "FFI 无 miniapp.*；服务端无小程序路由；无小程序包与运行时平面。",
    ),
    IntegrationRow(
        "搜索", "BLOCKED", "PagesC.kt:61",
        "FFI 无 search.* 全局搜索方法；服务端无搜索路由；friends/conversations 仅全量列表，不构成搜索契约。",
    ),
    IntegrationRow(
        "文章阅读", "BLOCKED", "PagesC.kt:179",
        "FFI 无 article.*；服务端无文章路由；无图文媒体平面。",
    ),
    IntegrationRow(
        "位置共享", "BLOCKED", "PagesC.kt:194",
        "FFI 无 discovery.location.*；服务端无位置/地图路由；无定位与实时位置平面。",
    ),
    IntegrationRow(
        "我的状态", "BLOCKED", "PagesD.kt:759",
        "FFI 无 status.*；服务端无状态路由；无图片/视频媒体平面。",
    ),
    IntegrationRow(
        "收藏", "BLOCKED", "PagesD.kt:858",
        "FFI 无 favorite.*；服务端无收藏路由；无收藏媒体平面。",
    ),
    IntegrationRow(
        "卡包", "BLOCKED", "PagesD.kt:878",
        "FFI 无 card.*；服务端无卡券/核销路由；无卡券媒体平面。",
    ),
    IntegrationRow(
        "表情", "BLOCKED", "PagesD.kt:898",
        "FFI 无 sticker.*；服务端无表情资源路由；无表情资源平面。",
    ),
    IntegrationRow(
        "服务（钱包）", "BLOCKED", "PagesE.kt:14",
        "FFI 无 commerce/wallet.*；服务端无支付/资金路由；无支付清算平面。不渲染伪造余额与服务网格。",
    ),
    IntegrationRow(
        "收付款", "BLOCKED", "PagesE.kt:31",
        "FFI 无 pay.*；服务端无支付路由；无相机扫码与支付清算平面。",
    ),
    IntegrationRow(
        "转账", "BLOCKED", "PagesE.kt:47",
        "FFI 无 transfer.*；服务端无资金转账路由；无支付清算平面。",
    ),
    IntegrationRow(
        "红包", "BLOCKED", "PagesE.kt:62",
        "FFI 无 redpacket.*；服务端无红包路由；无资金与媒体平面。",
    ),
    IntegrationRow(
        "音视频通话", "BLOCKED", "PagesE.kt:77",
        "FFI 无 call/rtc.*；服务端无通话信令路由；无 WebRTC/音视频媒体平面。",
    ),
    IntegrationRow(
        "朋友圈主页", "BLOCKED", "PagesF.kt:14",
        "同朋友圈：FFI 无 moment.*、服务端无路由、无媒体平面。",
    ),
    IntegrationRow(
        "小店与卡包", "BLOCKED", "PagesF.kt:29",
        "FFI 无 shop/card.*；服务端无电商/卡券路由；无商品/支付媒体平面。",
    ),
    IntegrationRow(
        "贴图作品", "BLOCKED", "PagesF.kt:44",
        "FFI 无 sticker.*；服务端无表情资源路由；无图片创作与资源平面。",
    ),
    IntegrationRow(
        "群聊信息", "BLOCKED", "GroupInfoPage.kt:12",
        "FFI 无 group.*（成员/名称/公告/设置均未导出）；服务端无群路由。群二维码入口见上方【交接】行。",
    ),
    IntegrationRow(
        "聊天设置", "BLOCKED", "ChatSettingsPage.kt:12",
        "FFI 无 settings.* 持久化；服务端无 settings 路由；开关不伪造生效。",
    ),
    IntegrationRow(
        "存储空间", "BLOCKED", "StoragePage.kt:12",
        "FFI 无 storage.*；CoreRepository 无本地缓存清理入口；不显示伪造占用数字。",
    ),
    IntegrationRow(
        "支付消息", "BLOCKED", "PaymentChatPage.kt:12",
        "FFI 无 commerce/pay.*；服务端无支付路由；不渲染伪造账单通知。",
    ),
    IntegrationRow(
        "账号安全", "BLOCKED", "AccountSecurityPage.kt:12",
        "FFI 无 account.security.*（改密/设备/应急联系人/保护）；服务端无路由。",
    ),
    IntegrationRow(
        "音视频通话设置", "BLOCKED", "AvCallSettingsPage.kt:11",
        "无 call/rtc FFI、无媒体平面、无 settings 持久化。",
    ),
    IntegrationRow(
        "聊天记录管理", "BLOCKED", "ChatHistoryPage.kt:12",
        "FFI 无 history.manage.*；服务端无路由；CoreRepository 无本地消息库清理方法。",
    ),
    IntegrationRow(
        "界面与显示", "BLOCKED", "DisplaySettingsPage.kt:11",
        "FFI 无 settings.* 持久化（深色/字号/语言）；服务端无路由。",
    ),
    IntegrationRow(
        "朋友权限", "BLOCKED", "FriendPermissionsPage.kt:12",
        "FFI 无 friend.permission.*；服务端无权限字段；好友申请仅 create/accept/decline。",
    ),
    IntegrationRow(
        "更多设置", "BLOCKED", "MoreSettingsPage.kt:11",
        "FFI 无 settings.* 持久化；服务端无路由。",
    ),
    IntegrationRow(
        "通知设置", "BLOCKED", "NotificationSettingsPage.kt:12",
        "FFI 无 settings.notification.*；registerPushToken 仅注册 token，不提供通知偏好读写。",
    ),
    IntegrationRow(
        "个人信息与权限", "BLOCKED", "PrivacyPermissionsPage.kt:11",
        "FFI 无 privacy.*；服务端无隐私路由。",
    ),
    IntegrationRow(
        "其他功能", "BLOCKED", "SettingsOtherPage.kt:11",
        "FFI 无 discover/assist.*；服务端无对应路由。",
    ),
)

@Composable
fun IntegrationStatusSheet(onDismiss: () -> Unit) {
    val realCount = integrationMatrix.count { it.status == "REAL" }
    val partialCount = integrationMatrix.count { it.status == "PARTIAL" }
    val blockedCount = integrationMatrix.count { it.status == "BLOCKED" }

    WxSheet(visible = true, onDismiss = onDismiss) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 8.dp, top = 14.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("版本与接入状态", style = WxType.navTitle, modifier = Modifier.weight(1f))
            WxButtons.WxNavIconButton(
                onClick = onDismiss,
                icon = WxIcons.Nav.Close,
                iconSize = 18.dp,
                hotZone = 32.dp,
                contentDescription = "关闭",
            )
        }
        Text(
            "REAL $realCount · PARTIAL $partialCount · BLOCKED $blockedCount（共 ${integrationMatrix.size} 条；" +
                "44 个路由页面 + 3 个二维码交接入口子项）。证据为当前工作树 file:line，可抽查；" +
                "BLOCKED 均写明缺失层，不渲染伪造条目。",
            fontSize = 11.sp,
            color = WxColor.ink3,
            modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp),
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 16.dp, bottom = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            StatusBadge("REAL $realCount", WxColor.green)
            StatusBadge("PARTIAL $partialCount", WxColor.orange)
            StatusBadge("BLOCKED $blockedCount", WxColor.ink3)
        }
        LazyColumn(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(max = 520.dp),
        ) {
            items(integrationMatrix, key = { it.title }) { row ->
                IntegrationStatusRow(row)
            }
        }
    }
}

@Composable
private fun StatusBadge(text: String, color: androidx.compose.ui.graphics.Color) {
    Box(
        modifier = Modifier
            .clip(RoundedCornerShape(4.dp))
            .background(color.copy(alpha = 0.12f))
            .padding(horizontal = 8.dp, vertical = 3.dp),
    ) {
        Text(text = text, fontSize = 11.sp, color = color, fontWeight = FontWeight.Medium)
    }
}

@Composable
private fun IntegrationStatusRow(row: IntegrationRow) {
    val color = when (row.status) {
        "REAL" -> WxColor.green
        "PARTIAL" -> WxColor.orange
        else -> WxColor.ink3
    }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = row.title + if (row.handoff) "（交接）" else "",
                fontSize = 15.sp,
                color = WxColor.ink,
                maxLines = 1,
            )
            Text(
                text = row.evidence,
                fontSize = 10.sp,
                color = WxColor.link,
                maxLines = 2,
                modifier = Modifier.padding(top = 2.dp),
            )
            Text(
                text = row.detail,
                fontSize = 11.sp,
                color = WxColor.ink3,
                maxLines = 5,
                modifier = Modifier.padding(top = 2.dp),
            )
        }
        Spacer(Modifier.width(10.dp))
        StatusBadge(text = row.status, color = color)
    }
}
