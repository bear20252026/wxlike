package com.wxlike.mobile.ui.v2.components

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.PathBuilder
import androidx.compose.ui.graphics.vector.path
import androidx.compose.ui.unit.dp

/**
 * WxLike v4 二级页图标库（ui-v4-spec.md 第 3 节控件归属）。
 *
 * 仅补本批二级页所需、[WxIcons] 中没有的图标；键名保持清单字面值，后续页面代理只许引用、
 * 不许再改本文件。已在 [WxIcons] 存在的同形图标（Nav.ChevronLeft/More/Search、
 * Common.Check/ChevronDown）以别名复用，不重复绘制。
 *
 * 约定与 [WxIcons] 一致：viewport 24×24，尺寸在调用处用 `.size(dp)` 决定，颜色由调用处 tint。
 */
// C-2：v4 二级页图标集合仅模块内可见（internal）；对外唯一图标入口是 public 的 [WxIcons]。
internal object WxIconsV4 {

    object Nav {
        /** 返回左箭头（复用 WxIcons.Nav.Back）。 */
        val ChevronLeft: ImageVector = WxIcons.Nav.Back

        /** 更多「•••」（复用 WxIcons.Nav.More）。 */
        val More: ImageVector = WxIcons.Nav.More

        /** 搜索（复用 WxIcons.Nav.Search）。 */
        val Search: ImageVector = WxIcons.Nav.Search

        /** 设置齿轮（17 支付会话右上角）。 */
        val Gear = wxVector("Nav.Gear") {
            vStroke(1.7f) {
                circle(12f, 12f, 3.1f)
                moveTo(12f, 2.6f); lineTo(12f, 5.2f)
                moveTo(12f, 18.8f); lineTo(12f, 21.4f)
                moveTo(2.6f, 12f); lineTo(5.2f, 12f)
                moveTo(18.8f, 12f); lineTo(21.4f, 12f)
                moveTo(5.35f, 5.35f); lineTo(7.2f, 7.2f)
                moveTo(16.8f, 16.8f); lineTo(18.65f, 18.65f)
                moveTo(18.65f, 5.35f); lineTo(16.8f, 7.2f)
                moveTo(7.2f, 16.8f); lineTo(5.35f, 18.65f)
            }
        }

        /** 二维码（17 支付会话 / 群二维码）。 */
        val QrCode = wxVector("Nav.QrCode") {
            vStroke(1.7f) {
                roundRect(3f, 3f, 7f, 7f, 1.2f)
                roundRect(14f, 3f, 7f, 7f, 1.2f)
                roundRect(3f, 14f, 7f, 7f, 1.2f)
            }
            vFill {
                roundRect(5.2f, 5.2f, 2.6f, 2.6f, 0.6f)
                roundRect(16.2f, 5.2f, 2.6f, 2.6f, 0.6f)
                roundRect(5.2f, 16.2f, 2.6f, 2.6f, 0.6f)
                roundRect(14.6f, 14.6f, 2.1f, 2.1f, 0.4f)
                roundRect(18.4f, 14.6f, 2.1f, 2.1f, 0.4f)
                roundRect(14.6f, 18.4f, 2.1f, 2.1f, 0.4f)
                roundRect(18.4f, 18.4f, 2.1f, 2.1f, 0.4f)
            }
        }
    }

    object Common {
        /** 扬声器（07 音视频通话）。 */
        val Speaker = wxVector("Common.Speaker") {
            vStroke(1.7f) {
                moveTo(4f, 9.6f); lineTo(7.4f, 9.6f); lineTo(11.8f, 5.8f)
                lineTo(11.8f, 18.2f); lineTo(7.4f, 14.4f); lineTo(4f, 14.4f); close()
                moveTo(14.8f, 9.2f); curveTo(16.2f, 10.6f, 16.2f, 13.4f, 14.8f, 14.8f)
                moveTo(17f, 7.2f); curveTo(19.4f, 9.6f, 19.4f, 14.4f, 17f, 16.8f)
            }
        }

        /** 静音扬声器（07 音视频通话）。 */
        val SpeakerOff = wxVector("Common.SpeakerOff") {
            vStroke(1.7f) {
                moveTo(4f, 9.6f); lineTo(7.4f, 9.6f); lineTo(11.8f, 5.8f)
                lineTo(11.8f, 18.2f); lineTo(7.4f, 14.4f); lineTo(4f, 14.4f); close()
                moveTo(15.2f, 9.6f); lineTo(19.6f, 14.4f)
                moveTo(19.6f, 9.6f); lineTo(15.2f, 14.4f)
            }
        }

        /** 勾选（复用 WxIcons.Common.Check）。 */
        val Check: ImageVector = WxIcons.Common.Check

        /** 下拉箭头（复用 WxIcons.Common.ChevronDown）。 */
        val ChevronDown: ImageVector = WxIcons.Common.ChevronDown

        /** 导出/导入方框箭头（06 聊天记录管理「导入与导出」，线性）。 */
        val Export = wxVector("Common.Export") {
            vStroke(1.7f) {
                moveTo(9.4f, 3.6f); lineTo(19.6f, 3.6f); lineTo(19.6f, 13.8f)
                roundRect(4.0f, 6.2f, 11.2f, 12.0f, 1.7f)
                moveTo(7.4f, 12.2f); lineTo(12.6f, 12.2f)
                moveTo(10.3f, 9.8f); lineTo(12.7f, 12.2f); lineTo(10.3f, 14.6f)
            }
        }

        /** 时钟 + 逆时针回退箭头（06「备份与恢复」，线性）。 */
        val HistoryClock = wxVector("Common.HistoryClock") {
            vStroke(1.7f) {
                circle(12.2f, 13.4f, 7.4f)
                moveTo(12.2f, 13.4f); lineTo(12.2f, 9.8f)
                moveTo(12.2f, 13.4f); lineTo(14.7f, 14.8f)
                moveTo(13.6f, 5.0f); curveTo(9.4f, 4.4f, 5.8f, 7.2f, 5.3f, 11.2f)
                moveTo(3.7f, 10.0f); lineTo(5.3f, 11.4f); lineTo(6.9f, 10.1f)
            }
        }
    }

    object Chat {
        /** 语音圆钮内声波（02 输入栏左侧）。 */
        val Voice = wxVector("Chat.Voice") {
            vStroke(1.5f) { circle(12f, 12f, 9f) }
            vStroke(1.5f) {
                moveTo(9.3f, 10.5f); lineTo(10.9f, 10.5f); lineTo(13.3f, 8.7f)
                lineTo(13.3f, 15.3f); lineTo(10.9f, 13.5f); lineTo(9.3f, 13.5f); close()
                moveTo(14.7f, 10.9f); curveTo(15.5f, 11.7f, 15.5f, 12.3f, 14.7f, 13.1f)
            }
        }

        /** 表情圆钮（02 输入栏）。 */
        val Emoji = wxVector("Chat.Emoji") {
            vStroke(1.7f) { circle(12f, 12f, 9f) }
            vFill {
                circle(9.3f, 10.2f, 1.0f)
                circle(14.7f, 10.2f, 1.0f)
            }
            vStroke(1.7f) {
                moveTo(8.3f, 14.3f); curveTo(9.7f, 16.3f, 14.3f, 16.3f, 15.7f, 14.3f)
            }
        }

        /** 加号圆钮（02 输入栏右侧）。 */
        val Plus = wxVector("Chat.Plus") {
            vStroke(1.8f) {
                circle(12f, 12f, 9f)
                moveTo(12f, 8f); lineTo(12f, 16f)
                moveTo(8f, 12f); lineTo(16f, 12f)
            }
        }

        /** 麦克风（02 附件面板展开时输入框内右侧；竖条麦 + 底部弧）。 */
        val Mic = wxVector("Chat.Mic") {
            vFill { roundRect(10.2f, 3.4f, 3.6f, 8.6f, 1.8f) }
            vStroke(1.6f) {
                moveTo(7.6f, 11.4f)
                curveTo(7.6f, 15.4f, 9.9f, 17.4f, 12f, 17.4f)
                curveTo(14.1f, 17.4f, 16.4f, 15.4f, 16.4f, 11.4f)
                moveTo(12f, 17.4f); lineTo(12f, 20.4f)
                moveTo(9.4f, 20.4f); lineTo(14.6f, 20.4f)
            }
        }
    }

    object Attach {
        /** 相册（02 七宫格，实心：黑底照片 + 镂空山景/太阳）。 */
        val Album = wxVector("Attach.Album") {
            vFill(fillType = PathFillType.EvenOdd) {
                roundRect(3.5f, 5.5f, 17f, 13.5f, 2.2f)
                circle(15.7f, 9.3f, 1.35f)
                moveTo(5.2f, 16.9f)
                lineTo(9.0f, 12.0f); lineTo(11.4f, 14.7f); lineTo(13.2f, 12.7f)
                lineTo(18.8f, 16.9f); lineTo(18.8f, 17.7f); lineTo(5.2f, 17.7f); close()
            }
        }

        /** 拍摄（02 七宫格，实心相机：机身 + 取景器凸起 + 镂空镜头环）。 */
        val Camera = wxVector("Attach.Camera") {
            vFill(fillType = PathFillType.EvenOdd) {
                moveTo(8.6f, 8.0f); lineTo(9.9f, 5.7f); lineTo(14.1f, 5.7f); lineTo(15.4f, 8.0f); close()
                roundRect(3.0f, 8.0f, 18.0f, 11.6f, 2.2f)
                circle(12f, 13.8f, 3.7f)
                circle(12f, 13.8f, 1.7f)
            }
        }

        /** 位置（02 七宫格，实心水滴针 + 镂空圆心）。 */
        val Location = wxVector("Attach.Location") {
            vFill(fillType = PathFillType.EvenOdd) {
                moveTo(12f, 21.5f)
                curveTo(12f, 21.5f, 5.4f, 14.9f, 5.4f, 9.8f)
                curveTo(5.4f, 6.0f, 8.3f, 3.2f, 12f, 3.2f)
                curveTo(15.7f, 3.2f, 18.6f, 6.0f, 18.6f, 9.8f)
                curveTo(18.6f, 14.9f, 12f, 21.5f, 12f, 21.5f)
                close()
                circle(12f, 9.8f, 2.4f)
            }
        }

        /** 收藏（02 七宫格，实心立方体三面）。 */
        val Favorite = wxVector("Attach.Favorite") {
            vFill {
                moveTo(12f, 3.6f); lineTo(19.2f, 7.4f); lineTo(12f, 11.2f); lineTo(4.8f, 7.4f); close()
                moveTo(4.8f, 8.3f); lineTo(11.4f, 11.8f); lineTo(11.4f, 19.6f); lineTo(4.8f, 16.1f); close()
                moveTo(19.2f, 8.3f); lineTo(12.6f, 11.8f); lineTo(12.6f, 19.6f); lineTo(19.2f, 16.1f); close()
            }
        }

        /** 个人名片（02 七宫格，实心头肩人像）。 */
        val ContactCard = wxVector("Attach.ContactCard") {
            vFill {
                circle(12f, 8.7f, 3.1f)
                moveTo(4.7f, 19.7f)
                curveTo(5.0f, 16.0f, 8.1f, 14.3f, 12f, 14.3f)
                curveTo(15.9f, 14.3f, 19.0f, 16.0f, 19.3f, 19.7f)
                close()
            }
        }

        /** 文件（02 七宫格，实心文件夹 + 镂空开口线）。 */
        val File = wxVector("Attach.File") {
            vFill(fillType = PathFillType.EvenOdd) {
                roundRect(4.6f, 5.4f, 6.8f, 2.9f, 1.0f)
                roundRect(3.8f, 7.8f, 16.4f, 12.4f, 1.8f)
                roundRect(5.3f, 9.7f, 13.4f, 1.5f, 0.75f)
            }
        }

        /** 音乐（02 七宫格，实心双音符 + 横梁 + 左上小音符）。 */
        val Music = wxVector("Attach.Music") {
            vFill {
                circle(7.2f, 17.7f, 2.5f)
                circle(16.4f, 15.7f, 2.5f)
                roundRect(8.9f, 7.0f, 1.6f, 10.9f, 0.8f)
                roundRect(18.1f, 5.0f, 1.6f, 10.9f, 0.8f)
                moveTo(8.9f, 7.0f); lineTo(19.7f, 4.6f); lineTo(19.7f, 7.5f); lineTo(8.9f, 9.9f); close()
                circle(5.7f, 13.1f, 1.6f)
                roundRect(6.8f, 8.9f, 1.1f, 4.4f, 0.55f)
                moveTo(7.9f, 8.9f); curveTo(9.5f, 9.5f, 9.3f, 11.1f, 7.9f, 11.5f); close()
            }
        }
    }

    object Member {
        /** 群成员「+」添加（03 虚线格内）。 */
        val Add = wxVector("Member.Add") {
            vStroke(1.8f) {
                moveTo(12f, 5.5f); lineTo(12f, 18.5f)
                moveTo(5.5f, 12f); lineTo(18.5f, 12f)
            }
        }
    }
}

/* ------------------------------------------------------------------ 矢量构建辅助（照抄 WxIcons.kt，文件内私有） */

private fun wxVector(name: String, block: ImageVector.Builder.() -> Unit): ImageVector =
    ImageVector.Builder(
        name = "WxIconsV4.$name",
        defaultWidth = 24.dp,
        defaultHeight = 24.dp,
        viewportWidth = 24f,
        viewportHeight = 24f,
    ).apply(block).build()

private fun ImageVector.Builder.vStroke(
    width: Float = 1.7f,
    color: Color = Color(0xFF191919),
    block: PathBuilder.() -> Unit,
) {
    path(
        fill = null,
        stroke = SolidColor(color),
        strokeLineWidth = width,
        strokeLineCap = StrokeCap.Round,
        strokeLineJoin = StrokeJoin.Round,
        pathBuilder = block,
    )
}

private fun ImageVector.Builder.vFill(
    color: Color = Color(0xFF191919),
    fillType: PathFillType = PathFillType.NonZero,
    block: PathBuilder.() -> Unit,
) {
    path(fill = SolidColor(color), pathFillType = fillType, pathBuilder = block)
}

private fun PathBuilder.circle(cx: Float, cy: Float, r: Float) {
    val k = 0.5522847498f * r
    moveTo(cx, cy - r)
    curveTo(cx + k, cy - r, cx + r, cy - k, cx + r, cy)
    curveTo(cx + r, cy + k, cx + k, cy + r, cx, cy + r)
    curveTo(cx - k, cy + r, cx - r, cy + k, cx - r, cy)
    curveTo(cx - r, cy - k, cx - k, cy - r, cx, cy - r)
    close()
}

private fun PathBuilder.roundRect(x: Float, y: Float, w: Float, h: Float, r: Float) {
    val rr = minOf(r, w / 2f, h / 2f)
    moveTo(x + rr, y)
    lineTo(x + w - rr, y)
    curveTo(x + w - rr * 0.45f, y, x + w, y + rr * 0.45f, x + w, y + rr)
    lineTo(x + w, y + h - rr)
    curveTo(x + w, y + h - rr * 0.45f, x + w - rr * 0.45f, y + h, x + w - rr, y + h)
    lineTo(x + rr, y + h)
    curveTo(x + rr * 0.45f, y + h, x, y + h - rr * 0.45f, x, y + h - rr)
    lineTo(x, y + rr)
    curveTo(x, y + rr * 0.45f, x + rr * 0.45f, y, x + rr, y)
    close()
}
