package com.wxlike.mobile.ui.v2.components

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.foundation.text.InlineTextContent
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.Placeholder
import androidx.compose.ui.text.PlaceholderVerticalAlign
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.data.BuiltInEmoji

/**
 * 把消息里的 `[emoji:001]` 标记渲染成内置表情图片。
 *
 * 只处理文本中的标记，不改变消息类型：一条消息里可以同时有文字和多个表情，
 * 视觉上就是设计图里的“一个气泡内一串表情”，而不是每个表情一条图片消息。
 * 未知标记会原样显示，避免吞掉跨端尚未识别的文本。
 */
@Composable
fun InlineEmojiText(
    text: String,
    style: TextStyle,
    modifier: Modifier = Modifier,
    emojiSize: Dp = 24.dp,
    maxLines: Int = Int.MAX_VALUE,
    overflow: TextOverflow = TextOverflow.Clip,
    textAlign: TextAlign? = null,
) {
    val context = LocalContext.current
    val rendered = remember(text, context, emojiSize) {
        val inline = LinkedHashMap<String, InlineTextContent>()
        val builder = AnnotatedString.Builder()
        BuiltInEmoji.parts(context, text).forEachIndexed { index, part ->
            if (part.text != null) {
                builder.append(part.text)
            } else if (part.resId != 0) {
                val id = "builtin-emoji-$index"
                builder.appendInlineContent(id, "[表情]")
                inline[id] = InlineTextContent(
                    placeholder = Placeholder(
                        // Placeholder 的宽高是 TextUnit（sp）；emojiSize 为 Dp，取其数值转 sp
                        // （表情图在占位盒内 fillMaxSize，数值与 dp 等宽即可）。
                        width = emojiSize.value.sp,
                        height = emojiSize.value.sp,
                        placeholderVerticalAlign = PlaceholderVerticalAlign.TextCenter,
                    ),
                ) {
                    Image(
                        painter = painterResource(part.resId),
                        contentDescription = null,
                        modifier = Modifier.fillMaxSize(),
                    )
                }
            }
        }
        builder.toAnnotatedString() to inline
    }
    Text(
        text = rendered.first,
        inlineContent = rendered.second,
        style = style,
        modifier = modifier,
        maxLines = maxLines,
        overflow = overflow,
        textAlign = textAlign ?: TextAlign.Unspecified,
    )
}
