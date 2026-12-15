package com.wxlike.mobile.ui.v2.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor

/**
 * v4 聊天类共享控件库（ui-v4-spec.md 第 1/3 节，400×890dp 画布）。
 * 页面代理只许调用本文件控件，不许在页面里写字面尺寸 / 裸色值。
 */

/* ---------------- 尺寸常量（spec 第 1 节实测） ---------------- */

private val INPUT_BAR_H = 52.dp          // 输入栏高
private val INPUT_BAR_BG = WxColor.chatBar
private val INPUT_HAIRLINE = WxColor.switchOff
private val VOICE_BTN = 26.7.dp          // 语音/表情/加号圆钮直径
private val VOICE_START = 10.7.dp        // 语音钮左距
private val FIELD_H = 38.7.dp            // 输入框高
private val FIELD_START = 11.3.dp        // 输入框左距（10.7+26.7+11.3=48.7）
private val FIELD_END = 11.3.dp
private val EMOJI_PLUS_GAP = 13.3.dp     // 表情与加号间距（x322.7 → x362.7）
private val PLUS_END = 10.7.dp
private val FIELD_RADIUS = 8.dp
private val SEND_BTN_H = 32.dp           // 发送钮高（微信输入栏发送态）
private val SEND_BTN_RADIUS = 6.dp
private val SEND_BTN_PAD_H = 12.dp
private val SEND_BTN_FONT = 14.sp

private val SHEET_H = 319.dp             // 附件面板总高
private val SHEET_PAD_START = 33.dp      // 七宫格左 padding
private val SHEET_PAD_TOP = 20.dp
private val TILE = 57.dp                 // 磁贴边长
private val TILE_RADIUS = 16.dp
private val TILE_ICON = 22.dp
private val TILE_GAP_X = 35.dp           // 水平节距 92 = 57 + 35
private val TILE_GAP_Y = 25.7.dp         // 行节距 106.7 = 57 + 6(标签距) + ~18(标签) + 25.7
private val TILE_LABEL_GAP = 6.dp

private val MEMBER_AVATAR = 56.dp        // 03 稿实测 168px/3（任务文字 34.7dp 与稿面不符，以稿为准）
private val MEMBER_RADIUS = 6.dp
private val MEMBER_SIDE_PAD = 20.dp      // 03 稿实测左右 60px/3
private val MEMBER_GAP_X = 20.dp         // 节距 76dp = 56 + 20（03 稿实测 228px/3）
private val MEMBER_GAP_Y = 22.dp
private val MEMBER_NAME_W = 56.dp
private val MEMBER_MORE_H = 56.dp

/**
 * 聊天输入栏：高 52dp、底 #F8F8F8、顶 1px #E5E5E5；
 * 左语音圆钮 26.7dp（描边圆 + 声波），中间输入框 weight 自适应（360/400dp 均不溢出），
 * 右表情 / 加号圆钮 26.7dp。[readOnlyHint] = true 时输入框只显示居中灰字「可按住 转文字」。
 */
@Composable
fun WxChatInputBar(
    value: String,
    onValueChange: (String) -> Unit,
    hint: String = "",
    readOnlyHint: Boolean = false,
    onVoice: () -> Unit = {},
    onEmoji: () -> Unit = {},
    onPlus: () -> Unit = {},
    onSend: () -> Unit = {},
    /** 表情草稿等无输入文字但可发送的状态；为 true 时加号位切换为发送钮。 */
    canSend: Boolean = false,
    trailingIcon: ImageVector? = null,
    trailingIconSize: Dp = 18.dp,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(INPUT_BAR_BG),
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(1.dp)
                .background(INPUT_HAIRLINE),
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(INPUT_BAR_H),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            // 语音圆钮
            Box(
                modifier = Modifier
                    .padding(start = VOICE_START)
                    .size(VOICE_BTN)
                    .clip(CircleShape)
                    .clickable(onClick = onVoice),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    WxIconsV4.Chat.Voice,
                    contentDescription = "语音",
                    tint = WxColor.ink,
                    modifier = Modifier.size(VOICE_BTN),
                )
            }

            // 输入框（weight 占满中间，保证 360dp 视口不溢出）
            Box(
                modifier = Modifier
                    .weight(1f)
                    .padding(start = FIELD_START, end = FIELD_END)
                    .height(FIELD_H)
                    .clip(RoundedCornerShape(FIELD_RADIUS))
                    .background(WxColor.white),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (readOnlyHint) {
                    Text(
                        text = "可按住 转文字",
                        fontSize = 15.sp,
                        color = WxColor.ink3,
                        maxLines = 1,
                        modifier = Modifier.fillMaxWidth(),
                        textAlign = TextAlign.Center,
                    )
                } else {
                    BasicTextField(
                        value = value,
                        onValueChange = onValueChange,
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(
                                start = 10.dp,
                                end = if (trailingIcon != null) 28.dp else 10.dp,
                            ),
                        textStyle = TextStyle(fontSize = 15.sp, color = WxColor.ink),
                        singleLine = true,
                        decorationBox = { innerTextField ->
                            Box(contentAlignment = Alignment.CenterStart) {
                                if (value.isEmpty()) {
                                    Text(
                                        text = hint,
                                        fontSize = 15.sp,
                                        color = WxColor.ink3,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                innerTextField()
                            }
                        },
                    )
                }
                if (trailingIcon != null) {
                    Icon(
                        trailingIcon,
                        contentDescription = null,
                        tint = WxColor.ink3,
                        modifier = Modifier
                            .align(Alignment.CenterEnd)
                            .padding(end = 8.dp)
                            .size(trailingIconSize),
                    )
                }
            }

            // 表情
            Icon(
                WxIconsV4.Chat.Emoji,
                contentDescription = "表情",
                tint = WxColor.ink,
                modifier = Modifier
                    .size(VOICE_BTN)
                    .clickable(onClick = onEmoji),
            )
            Spacer(Modifier.width(EMOJI_PLUS_GAP))
            // 发送按钮态：输入文字非空或表情草稿非空时，加号位切换为绿底白字「发送」；
            // 否则保持加号。点击统一走 onSend（ChatPageActions.sendText 合并草稿 tokens 为一条消息）。
            if (value.isNotBlank() || canSend) {
                Box(
                    modifier = Modifier
                        .padding(end = PLUS_END)
                        .height(SEND_BTN_H)
                        .clip(RoundedCornerShape(SEND_BTN_RADIUS))
                        .background(WxColor.bubble)
                        .clickable(onClick = onSend)
                        .padding(horizontal = SEND_BTN_PAD_H),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = "发送",
                        fontSize = SEND_BTN_FONT,
                        fontWeight = FontWeight.Medium,
                        color = WxColor.white,
                    )
                }
            } else {
                // 加号
                Icon(
                    WxIconsV4.Chat.Plus,
                    contentDescription = "更多",
                    tint = WxColor.ink,
                    modifier = Modifier
                        .padding(end = PLUS_END)
                        .size(VOICE_BTN)
                        .clickable(onClick = onPlus),
                )
            }
        }
    }
}

/** 附件面板七宫格数据（顺序固定：相册/拍摄/位置/收藏/个人名片/文件/音乐）。 */
private val ATTACH_ITEMS: List<Pair<String, androidx.compose.ui.graphics.vector.ImageVector>> = listOf(
    "相册" to WxIconsV4.Attach.Album,
    "拍摄" to WxIconsV4.Attach.Camera,
    "位置" to WxIconsV4.Attach.Location,
    "收藏" to WxIconsV4.Attach.Favorite,
    "个人名片" to WxIconsV4.Attach.ContactCard,
    "文件" to WxIconsV4.Attach.File,
    "音乐" to WxIconsV4.Attach.Music,
)

/**
 * 聊天附件面板（02 稿）：自带半透明遮罩 + 底部 319dp 面板，顶 hairline 后 #F8F8F8；
 * 七宫格 4 列，磁贴 57×57dp 圆角 16dp 白底深色图标 22dp，左 padding 33dp、水平节距 92dp，
 * 标签 13sp #666666 距磁贴 6dp 居中。点击磁贴回调 [onPick]（参数为标签名），点遮罩调 [onDismiss]。
 */
@Composable
fun ChatAttachmentSheet(
    onDismiss: () -> Unit,
    onPick: (String) -> Unit = {},
) {
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(WxColor.mask)
            .clickable(onClick = onDismiss),
    ) {
        Column(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .height(SHEET_H)
                .background(WxColor.chatBar)
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClick = {},
                ),
        ) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(1.dp)
                    .background(WxColor.switchOff),
            )
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(start = SHEET_PAD_START, top = SHEET_PAD_TOP),
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(TILE_GAP_X)) {
                    ATTACH_ITEMS.take(4).forEach { (label, icon) ->
                        AttachTile(label, icon) { onPick(label) }
                    }
                }
                Spacer(Modifier.height(TILE_GAP_Y))
                Row(horizontalArrangement = Arrangement.spacedBy(TILE_GAP_X)) {
                    ATTACH_ITEMS.drop(4).forEach { (label, icon) ->
                        AttachTile(label, icon) { onPick(label) }
                    }
                }
            }
        }
    }
}

@Composable
private fun AttachTile(
    label: String,
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    onClick: () -> Unit,
) {
    Column(
        modifier = Modifier
            .width(TILE)
            .clickable(onClick = onClick),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            modifier = Modifier
                .size(TILE)
                .clip(RoundedCornerShape(TILE_RADIUS))
                .background(WxColor.white),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                icon,
                contentDescription = label,
                tint = WxColor.ink,
                modifier = Modifier.size(TILE_ICON),
            )
        }
        Spacer(Modifier.height(TILE_LABEL_GAP))
        Text(
            text = label,
            fontSize = 13.sp,
            color = WxColor.attachLabel,
            maxLines = 1,
        )
    }
}

/**
 * 群成员网格（03 稿实测）：[columns] 列（默认 5），头像 56dp 圆角 6dp 中性灰块 + 12sp #999999 单行省略；
 * 末位「+」为同尺寸虚线圆角方块（1px #C8C8C8、虚线 6/3dp），点击回调 [onAdd]；
 * [onMore] 非空时底部渲染居中「更多群成员 ⌄」行（15sp #576B95、行高 56dp）。
 */
@Composable
fun WxMemberGrid(
    members: List<String>,
    columns: Int = 5,
    onAdd: (() -> Unit)? = null,
    onMore: (() -> Unit)? = null,
    moreColor: Color = Color(0xFF858585),
) {
    val cells: List<String?> = buildList {
        members.forEach { add(it) }
        if (onAdd != null) add(null) // null 表示「+」添加格
    }
    val rows = cells.chunked(columns)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(WxColor.card)
            .padding(top = MEMBER_SIDE_PAD, bottom = MEMBER_SIDE_PAD),
    ) {
        rows.forEach { rowCells ->
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = MEMBER_SIDE_PAD),
                horizontalArrangement = Arrangement.spacedBy(MEMBER_GAP_X),
            ) {
                rowCells.forEach { member ->
                    if (member == null) {
                        AddMemberCell(onAdd = onAdd)
                    } else {
                        MemberCell(name = member)
                    }
                }
            }
            Spacer(Modifier.height(MEMBER_GAP_Y))
        }
        if (onMore != null) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(MEMBER_MORE_H)
                    .clickable(onClick = onMore),
                horizontalArrangement = Arrangement.Center,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "更多群成员",
                    fontSize = 15.sp,
                    color = moreColor,
                )
                Spacer(Modifier.width(4.dp))
                Icon(
                    WxIconsV4.Common.ChevronDown,
                    contentDescription = null,
                    tint = moreColor,
                    modifier = Modifier.size(16.dp),
                )
            }
        }
    }
}

@Composable
private fun MemberCell(name: String) {
    Column(
        modifier = Modifier.width(MEMBER_NAME_W),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            modifier = Modifier
                .size(MEMBER_AVATAR)
                .clip(RoundedCornerShape(MEMBER_RADIUS))
                .background(WxColor.field),
        )
        Spacer(Modifier.height(6.dp))
        Text(
            text = name,
            fontSize = 12.sp,
            color = WxColor.value,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun AddMemberCell(onAdd: (() -> Unit)?) {
    Box(
        modifier = Modifier
            .size(MEMBER_AVATAR)
            .dashedRoundedBorder(WxColor.memberDash, MEMBER_RADIUS)
            .clickable(enabled = onAdd != null) { onAdd?.invoke() },
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            WxIconsV4.Member.Add,
            contentDescription = "添加成员",
            tint = WxColor.chevron,
            modifier = Modifier.size(26.dp),
        )
    }
}

/** 1px 虚线圆角描边（虚线 6dp、间隔 3dp）。 */
private fun Modifier.dashedRoundedBorder(
    color: Color,
    radius: androidx.compose.ui.unit.Dp,
    dash: androidx.compose.ui.unit.Dp = 6.dp,
    gap: androidx.compose.ui.unit.Dp = 3.dp,
): Modifier = this.drawBehind {
    drawRoundRect(
        color = color,
        style = Stroke(
            width = 1.dp.toPx(),
            pathEffect = PathEffect.dashPathEffect(floatArrayOf(dash.toPx(), gap.toPx())),
        ),
        cornerRadius = CornerRadius(radius.toPx(), radius.toPx()),
    )
}
