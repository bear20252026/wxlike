package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.ui.v2.LocalWxRepository
import com.wxlike.mobile.ui.v2.WxBrand
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxAvatar
import com.wxlike.mobile.ui.v2.components.WxBrandIcons
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxCell
import com.wxlike.mobile.ui.v2.components.WxDivider
import com.wxlike.mobile.ui.v2.components.WxEmpty
import com.wxlike.mobile.ui.v2.components.WxHomeTopBar
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSheet
import com.wxlike.mobile.ui.v2.components.WxTabBar
import com.wxlike.mobile.ui.v2.data.WxChat
import com.wxlike.mobile.ui.v2.data.wxChats
import com.wxlike.mobile.ui.v2.data.wxQuickActions
import uniffi.wxlike_ffi.ConversationRow

/**
 * 聊天列表（01 聊天列表 1:1 还原）。
 *
 * 数据源：repo != null（真实 CoreRepository 可用）时走 conversations()，并具备
 * loading / empty / error 三态，任何情况下都不回退 demo；仅 repo == null（纯演示环境）
 * 才使用 wxChats 演示数据，且不显示假错误。切 Tab 重建后首帧为 Loading，不白屏、不闪 demo。
 * 顶栏：左 More、居中 WxLike(N)、右搜索 + 加号圆；行高 65dp、头像 40dp、时间右对齐；
 * 分割线 inset 63dp；订阅号/服务通知为 40dp 蓝方块 + 右上红点；底部品牌双气泡 Tab。
 * v3 不再渲染顶部状态条。
 */
@Composable
fun ChatsPage(nav: WxNav) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current

    var sheet by remember { mutableStateOf(false) }
    var refreshKey by remember { mutableStateOf(0) }
    // 真实仓库三态数据源：null=尚未拿到结果（首帧/重试中），空列表=请求成功但 0 条，realError=失败原因。
    // 硬约束：repo != null 时，realItems == null 绝不允许回退成 demo（判定见 resolveChatsUiState）。
    var realItems by remember { mutableStateOf<List<ChatItem>?>(null) }
    var realError by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(repo, refreshKey) {
        val r: CoreRepository = repo ?: return@LaunchedEffect
        // 重试/重进时先清错；首载失败时 realItems 仍为 null → 回到 Loading；
        // 若已有旧列表后刷新失败，保留旧列表（stale-while-revalidate），不把内容区清空。
        realError = null
        runCatching { r.conversations() }
            .onSuccess { page -> realItems = page.conversations.map { it.toChatItem() } }
            .onFailure { realError = normalizeChatsErrorMessage(it) }
    }

    // 仅 repo == null（纯演示环境）才构造 demo；真实仓库路径不触碰 buildDemoChatItems()。
    val demoItems = remember(repo) { if (repo == null) buildDemoChatItems() else emptyList() }
    val state = resolveChatsUiState(repoAvailable = repo != null, items = realItems, error = realError)
    // 顶栏未读数：demo 用演示数据，真实成功用真实列表，loading/empty/error 为 0。
    val items: List<ChatItem> = when (state) {
        ChatsUiState.Demo -> demoItems
        is ChatsUiState.Ready -> state.items
        else -> emptyList()
    }
    val unreadTotal = items.sumOf { it.unread }.coerceAtMost(999)

    WxScreen {
        WxHomeTopBar(
            title = "${WxBrand.appName}($unreadTotal)",
            leading = {
                // 01 稿面顶左为两点（bbox 20×6px ≈ 12×3.6dp，点径≈1.7dp）→ WxIcons.Nav.MoreTwo。
                WxButtons.WxNavIconButton(
                    onClick = { toast("更多 · 演示入口") },
                    icon = WxIcons.Nav.MoreTwo,
                    iconSize = 12.dp,
                    contentDescription = "更多",
                )
            },
            actions = {
                WxButtons.WxNavIconButton(
                    onClick = { nav.push(WxPage.SEARCH) },
                    icon = WxIcons.Nav.Search,
                    contentDescription = "搜索",
                )
                // 36dp 热区 + 8dp 间隔 => 两枚 24dp 图标视觉间距 20dp。
                Spacer(Modifier.width(8.dp))
                WxButtons.WxNavIconButton(
                    onClick = { sheet = true },
                    icon = WxIcons.Nav.PlusCircle,
                    contentDescription = "发起",
                )
            },
        )

        when (state) {
            // 纯演示环境（repo == null）：保留既有 demo 列表，不显示假错误/加载态。
            ChatsUiState.Demo -> ChatsListPane(
                items = demoItems,
                modifier = Modifier.weight(1f).fillMaxWidth(),
                onOpenChat = { nav.push(WxPage.CHAT, it) },
            )
            // 真实仓库：首次请求未完成 / 重试中 → 进度指示，绝不留白。
            ChatsUiState.Loading -> ChatsLoadingPane(Modifier.weight(1f).fillMaxWidth())
            // 真实仓库：请求成功但 0 条 → 明确空态 + 真实可点入口（复用既有 nav 契约）。
            ChatsUiState.Empty -> ChatsEmptyPane(
                nav = nav,
                modifier = Modifier.weight(1f).fillMaxWidth(),
            )
            // 真实仓库：请求失败 → 真实错误原因 + 重试（refreshKey 自增，LaunchedEffect 重发请求）。
            is ChatsUiState.Failed -> ChatsErrorPane(
                message = state.message,
                modifier = Modifier.weight(1f).fillMaxWidth(),
                onRetry = { refreshKey += 1 },
            )
            is ChatsUiState.Ready -> ChatsListPane(
                items = state.items,
                modifier = Modifier.weight(1f).fillMaxWidth(),
                onOpenChat = { nav.push(WxPage.CHAT, it) },
            )
        }

        WxTabBar(
            active = WxPage.CHATS,
            onSelect = { nav.switchTab(it) },
            chatBadge = unreadTotal,
            discoverDot = false,
        )

        WxSheet(visible = sheet, onDismiss = { sheet = false }) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 8.dp, vertical = 22.dp),
                horizontalArrangement = Arrangement.SpaceEvenly,
            ) {
                wxQuickActions.forEachIndexed { index, (label, glyph) ->
                    Column(
                        horizontalAlignment = Alignment.CenterHorizontally,
                        modifier = Modifier
                            .weight(1f)
                            .clickable {
                                sheet = false
                                when (label) {
                                    "扫一扫" -> nav.push(WxPage.SCAN)
                                    "收付款" -> nav.push(WxPage.PAY)
                                    "添加朋友" -> nav.push(WxPage.NEWFRIENDS)
                                    else -> toast("$label · 演示入口")
                                }
                            },
                    ) {
                        Box(
                            Modifier
                                .size(52.dp)
                                .clip(RoundedCornerShape(10.dp))
                                .background(WxColor.card),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(glyph, fontSize = 18.sp, color = WxColor.ink, fontWeight = FontWeight.Medium)
                        }
                        Text(label, style = WxType.caption, modifier = Modifier.padding(top = 8.dp))
                    }
                }
            }
            WxDivider()
            WxCell(label = "取消", showChevron = false, onClick = { sheet = false })
        }
    }
}

/* 底部 Tab 统一使用公共 WxComponents.WxTabBar（见 ChatsPage 调用处）。 */

/* ------------------------------------------------------------------ 真实仓库三态 */

/**
 * 聊天列表 UI 状态。仅由 [resolveChatsUiState] 产出；[Demo] 只在 repo == null（纯演示环境）时出现。
 */
internal sealed interface ChatsUiState {
    /** 无真实仓库（纯演示环境）：允许 demo 列表，不显示假错误。 */
    data object Demo : ChatsUiState

    /** 首次请求未完成 / 重试进行中：显示进度，不得空白。 */
    data object Loading : ChatsUiState

    /** 请求成功但 0 条会话：明确空态，禁止回退 demo。 */
    data object Empty : ChatsUiState

    /** 请求成功且有会话。 */
    data class Ready(val items: List<ChatItem>) : ChatsUiState

    /** 请求失败：[message] 为真实错误原因（服务端 message 或异常 toString）。 */
    data class Failed(val message: String) : ChatsUiState
}

/**
 * 由真实仓库请求结果推导三态（纯函数、无 Android/Compose 依赖，便于 JVM 单元测试）。
 *
 * 判定顺序（硬约束）：
 * 1. [repoAvailable] = false（repo == null）→ [ChatsUiState.Demo]，这是唯一允许 demo 的分支；
 * 2. 失败且尚无数据（error != null && items == null）→ [ChatsUiState.Failed]，保留真实错误，不吞掉；
 * 3. 尚未拿到结果（items == null，含切 Tab 重建后的首帧）→ [ChatsUiState.Loading]，绝不白屏/闪 demo；
 * 4. 成功但空列表（items.isEmpty()）→ [ChatsUiState.Empty]，不回退 demo；
 * 5. 非空 → [ChatsUiState.Ready]。
 */
internal fun resolveChatsUiState(
    repoAvailable: Boolean,
    items: List<ChatItem>?,
    error: String?,
): ChatsUiState = when {
    !repoAvailable -> ChatsUiState.Demo
    error != null && items == null -> ChatsUiState.Failed(error)
    items == null -> ChatsUiState.Loading
    items.isEmpty() -> ChatsUiState.Empty
    else -> ChatsUiState.Ready(items)
}

/**
 * 把请求异常归一化为可展示的真实错误原因：优先非空白 message（服务端 message），
 * 否则回退异常 toString（含异常类型与堆栈首行），绝不吞成空串。纯函数，便于单测。
 */
internal fun normalizeChatsErrorMessage(t: Throwable): String =
    t.message?.takeIf { it.isNotBlank() } ?: t.toString()

/** 会话列表（demo 与真实成功共用）：白底卡、65dp 行、点击进聊天。 */
@Composable
private fun ChatsListPane(
    items: List<ChatItem>,
    modifier: Modifier = Modifier,
    onOpenChat: (String) -> Unit,
) {
    LazyColumn(modifier = modifier.background(WxColor.card)) {
        itemsIndexed(items, key = { _, item -> item.id }) { index, item ->
            ChatRowItem(item, showDivider = index != items.lastIndex) {
                onOpenChat(item.id)
            }
        }
    }
}

/** 首载/重试中：居中绿色进度 + 文案，避免内容区纯白。 */
@Composable
private fun ChatsLoadingPane(modifier: Modifier = Modifier) {
    Box(
        modifier = modifier.background(WxColor.page),
        contentAlignment = Alignment.Center,
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            CircularProgressIndicator(
                modifier = Modifier.size(28.dp),
                strokeWidth = 2.5.dp,
                color = WxColor.green,
            )
            Text(
                "正在加载会话…",
                style = WxType.caption,
                modifier = Modifier.padding(top = 12.dp),
            )
        }
    }
}

/**
 * 真实空态：「暂无会话」+ 两个真实可点入口，复用既有导航契约，不自造第二套：
 * - 去通讯录：底部 Tab 契约 [WxNav.switchTab]（通讯录是一级 Tab）；
 * - 发起会话：复用本页「+」面板里「添加朋友」的既有目的地 [WxPage.NEWFRIENDS]。
 */
@Composable
private fun ChatsEmptyPane(nav: WxNav, modifier: Modifier = Modifier) {
    Box(
        modifier = modifier.background(WxColor.page),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 32.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            WxEmpty(
                title = "暂无会话",
                desc = "还没有会话，去通讯录添加朋友，或发起新的会话",
                icon = WxIcons.Moments.ChatBubble,
            )
            Spacer(Modifier.height(8.dp))
            Row(
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                WxButtons.WxGreenButton(
                    text = "去通讯录",
                    onClick = { nav.switchTab(WxPage.CONTACTS) },
                    modifier = Modifier.width(140.dp),
                )
                WxButtons.WxPillButton(
                    text = "发起会话",
                    onClick = { nav.push(WxPage.NEWFRIENDS) },
                    modifier = Modifier.width(140.dp),
                )
            }
        }
    }
}

/**
 * 失败态：真实错误原因（服务端 message 或异常 toString，可居中换行）+「重试」按钮。
 * 重试仅把 refreshKey 自增，[LaunchedEffect] 的 key 变化会重新执行 r.conversations()。
 */
@Composable
private fun ChatsErrorPane(
    message: String,
    modifier: Modifier = Modifier,
    onRetry: () -> Unit,
) {
    Box(
        modifier = modifier.background(WxColor.page),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 32.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(
                "会话加载失败",
                style = WxType.rowTitleSm.copy(
                    fontWeight = FontWeight.Medium,
                    color = WxColor.red,
                ),
            )
            Text(
                message.ifBlank { "未知错误" },
                style = WxType.caption.copy(color = WxColor.ink2, lineHeight = 16.sp),
                textAlign = TextAlign.Center,
                modifier = Modifier.padding(top = 10.dp),
            )
            Spacer(Modifier.height(20.dp))
            WxButtons.WxGreenButton(
                text = "重试",
                onClick = onRetry,
                modifier = Modifier.width(140.dp),
            )
        }
    }
}

/* ------------------------------------------------------------------ 行 */

internal data class ChatItem(
    val id: String,
    val title: String,
    val preview: String,
    val time: String,
    val unread: Int,
    val pinned: Boolean,
    val muted: Boolean,
    val isGroup: Boolean,
    val members: Int,
    val isFolder: Boolean = false,
    val draft: Boolean = false,
    val isOfficial: Boolean = false,
)

private fun WxChat.toChatItem(): ChatItem = ChatItem(
    id = id,
    title = name,
    preview = draft ?: last,
    time = time,
    unread = unread,
    pinned = pinned,
    muted = muted,
    isGroup = isGroup,
    members = members,
    isFolder = isFolder,
    draft = draft != null,
    isOfficial = isOfficial,
)

/**
 * 真实行：conv.list 只返回 conv/kind/title/members/unread/pending。
 * 没有 last_text / updated_at，所以预览位用会话类型与待发条数，绝不编造消息内容。
 */
private fun ConversationRow.toChatItem(): ChatItem {
    val group = kind.contains("group", ignoreCase = true) || members > 2
    val preview = when {
        pending > 0 -> "发送队列 $pending 条待发"
        group -> "群聊 · $members 人"
        else -> "单聊"
    }
    return ChatItem(
        id = conv,
        title = title.ifBlank { conv },
        preview = preview,
        time = "",
        unread = unread.coerceAtLeast(0).toInt(),
        pinned = false,
        muted = false,
        isGroup = group,
        members = members.toInt(),
    )
}

/**
 * 演示回退数据：在 wxChats 基础上补齐设计稿 01 固定出现的「订阅号 / 服务通知」蓝方块行。
 * 仅用于无 CoreRepository 的截图 / 演示场景；真实会话路径不经过这里。
 */
private fun buildDemoChatItems(): List<ChatItem> {
    val mapped = wxChats.map { it.toChatItem() }.toMutableList()
    mapped.removeAll { it.isOfficial }
    val special = listOf(
        ChatItem(
            id = "demo_subscription",
            title = "订阅号",
            preview = "你关注的内容有更新",
            time = "10:24",
            unread = 0,
            pinned = false,
            muted = false,
            isGroup = false,
            members = 0,
            isOfficial = true,
        ),
        ChatItem(
            id = "demo_service_notify",
            title = "服务通知",
            preview = "你的服务进度有新消息",
            time = "09:12",
            unread = 1,
            pinned = false,
            muted = false,
            isGroup = false,
            members = 0,
            isOfficial = true,
        ),
    )
    mapped.addAll(3.coerceAtMost(mapped.size), special)
    return mapped
}

/**
 * 01 会话行：65dp 高、左距 15dp、40dp 头像（radius 6）、头像右 gap 9dp、
 * 会话名 17sp SemiBold、预览 14sp ink2 单行省略、时间 12sp ink3 右对齐到行右缘；
 * 分割线 1px #F0F0F0 从 63dp 起。订阅号 / 服务通知使用 40dp 蓝方块 + 右上 8dp 红点。
 */
@Composable
private fun ChatRowItem(item: ChatItem, showDivider: Boolean, onClick: () -> Unit) {
    Column(Modifier.fillMaxWidth().background(WxColor.card)) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(WxDimen.chatCellHeight)
                .clickable(onClick = onClick),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Spacer(Modifier.width(15.dp))
            if (item.isOfficial) {
                OfficialIcon(item.title)
            } else {
                Box {
                    WxAvatar(
                        size = WxDimen.avatar,
                        radius = WxDimen.radiusSm,
                    )
                    if (item.unread > 0) {
                        WxBrandIcons.WxUnreadBadge(
                            count = item.unread,
                            modifier = Modifier
                                .align(Alignment.TopEnd)
                                .offset(x = 7.dp, y = (-7).dp),
                        )
                    }
                }
            }
            Spacer(Modifier.width(9.dp))
            Column(Modifier.weight(1f)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        item.title,
                        style = WxType.chatName,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    if (item.time.isNotBlank()) {
                        Text(
                            item.time,
                            style = WxType.caption,
                            maxLines = 1,
                            modifier = Modifier.padding(start = 8.dp),
                        )
                    }
                }
                Text(
                    if (item.draft) "[草稿] ${item.preview}" else item.preview,
                    style = WxType.rowSub.copy(
                        color = if (item.draft) WxColor.red else WxColor.ink2,
                    ),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(top = 4.dp),
                )
            }
            Spacer(Modifier.width(12.dp))
        }
        if (showDivider) {
            WxDivider(insetStart = 63.dp)
        }
    }
}

/**
 * 订阅号 / 服务通知蓝色方块（01 稿面 1:1）：45.6dp、8dp 圆角、蓝底 + 白色 18sp 汉字
 * （订阅号「订」/ 服务通知「服」），右上红点。品牌中性化：不再使用第三方字形矢量。
 */
@Composable
private fun OfficialIcon(title: String) {
    val glyph = if (title.contains("服务")) "服" else "订"
    Box(Modifier.size(45.6.dp)) {
        Box(
            Modifier
                .size(45.6.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(WxColor.blue),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = glyph,
                color = WxColor.white,
                fontSize = 18.sp,
                fontWeight = FontWeight.Medium,
            )
        }
        WxBrandIcons.WxUnreadBadge(
            count = 0,
            dot = true,
            modifier = Modifier
                .align(Alignment.TopEnd)
                .offset(x = 3.dp, y = (-3).dp),
        )
    }
}
