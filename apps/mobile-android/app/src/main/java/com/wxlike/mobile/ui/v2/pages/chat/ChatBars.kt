package com.wxlike.mobile.ui.v2.pages.chat

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.data.BuiltInEmoji
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType

/** 回复条：长按「回复」后显示，发送走 quote_of；取消则清空。 */
@Composable
internal fun ChatQuoteReplyBar(quote: ChatBubble, onCancel: () -> Unit) {
    val context = LocalContext.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(WxColor.chatBar)
            .padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            "回复：${BuiltInEmoji.displayText(context, quote.text).ifBlank { quoteKindFallback(quote.kind) }}",
            style = WxType.caption.copy(color = WxColor.ink3),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        Text(
            "取消",
            style = WxType.caption.copy(color = WxColor.link),
            modifier = Modifier.clickable { onCancel() },
        )
    }
}

/** 图片分片上传真实进度：比例来自服务端分片回执偏移，非本地估算。 */
@Composable
internal fun ChatUploadProgressBar(progress: Long, total: Long) {
    val fraction = uploadFraction(progress, total)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(WxColor.chatBar)
            .padding(horizontal = 14.dp, vertical = 6.dp),
    ) {
        Box(
            Modifier
                .fillMaxWidth()
                .height(4.dp)
                .clip(RoundedCornerShape(2.dp))
                .background(WxColor.switchOff),
        ) {
            Box(
                Modifier
                    .fillMaxWidth(fraction)
                    .height(4.dp)
                    .clip(RoundedCornerShape(2.dp))
                    .background(WxColor.tileBlue),
            )
        }
        Text(
            "图片上传中 ${uploadPercent(progress, total)}%（$progress/$total 字节）",
            style = WxType.caption.copy(fontSize = 10.sp, color = WxColor.ink3),
            modifier = Modifier.padding(top = 3.dp),
        )
    }
}

/** 表情草稿条：点选多个表情后先留在这里，发送时与文字合并成同一条消息。 */
@Composable
internal fun ChatEmojiDraftBar(draftEmoji: List<Int>, onClear: () -> Unit) {
    val context = LocalContext.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(WxColor.chatBar)
            .padding(horizontal = 14.dp, vertical = 5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = "表情 ${draftEmoji.size}",
            fontSize = 11.sp,
            color = WxColor.ink2,
        )
        Spacer(Modifier.width(8.dp))
        Row(
            modifier = Modifier.weight(1f),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            draftEmoji.take(6).forEach { resId ->
                Image(
                    painter = painterResource(resId),
                    contentDescription = BuiltInEmoji.label(context, resId),
                    modifier = Modifier.size(24.dp),
                    contentScale = ContentScale.Fit,
                )
            }
            if (draftEmoji.size > 6) {
                Text("+${draftEmoji.size - 6}", fontSize = 10.sp, color = WxColor.ink3)
            }
        }
        Text(
            text = "清空",
            fontSize = 11.sp,
            color = WxColor.link,
            modifier = Modifier
                .clip(RoundedCornerShape(4.dp))
                .clickable { onClear() }
                .padding(horizontal = 5.dp, vertical = 4.dp),
        )
    }
}
