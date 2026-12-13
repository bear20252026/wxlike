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
 * WxLike v3 自定义图标库（1:1 复刻设计稿，禁止 Material 默认图标近似）。
 *
 * C-2 架构边界：本对象是 app 模块**唯一 public 图标门面**；[WxIconsV4] 与 [WxBrandIcons]
 * 已降为 `internal`，仅在本模块内被既有页面复用，对外不可见。新增图标一律收敛到本对象，
 * 不得再导出新的 public 图标集合（由 scripts/qa/android-arch-guard.sh 第 4 条守卫）。
 *
 * 约定：
 * - 所有图标 viewport = 24×24，**尺寸在调用处用 `.size(dp)` 决定**（令牌：WxDimen.icon=18dp、
 *   WxDimen.iconSm=16dp、WxDimen.chevron=16dp、顶栏 24dp、05 网格 28dp）。
 * - 线形图标默认 1.6~1.8dp 圆头描边；实心图标用 [vFill]。
 * - 颜色在调用处通过 `Icon(imageVector, tint = ...)` 着色；矢量内 baked 颜色仅为占位。
 * - 渐变 / 多层 / Canvas 图标（品牌双气泡、彩色同心环、彩色立方、角标、字母索引、状态胶囊）
 *   放在 [WxBrandIcons]。
 *
 * 页面组只允许 `WxIcons.<分组>.<图标>` 引用，禁止 `Icons.Outlined.*`。
 */
object WxIcons {

    /* ============================================================ Tab 底部导航 */
    object Tab {
        /** 通讯录：人形 + 三条线（未选中，ink 描边）。IC-01-10 / IC-02-13 / IC-03-15 / IC-04-14 */
        val Contacts = wxVector("Tab.Contacts") {
            vStroke(1.7f) {
                circle(9f, 8f, 3f)
                moveTo(3.6f, 19.5f); curveTo(3.9f, 16.6f, 6.2f, 15f, 9f, 15f)
                curveTo(11.8f, 15f, 14.1f, 16.6f, 14.4f, 19.5f)
                moveTo(14.5f, 8f); lineTo(20.5f, 8f)
                moveTo(14.5f, 12f); lineTo(20.5f, 12f)
                moveTo(14.5f, 16f); lineTo(18.5f, 16f)
            }
        }

        /** 通讯录选中态：绿色实心人形 + 三条线（调用处 tint=WxColor.green）。IC-02-12 */
        val ContactsActive = wxVector("Tab.ContactsActive") {
            vFill { circle(9f, 8f, 3.1f) }
            vFill {
                moveTo(3.4f, 19.8f); curveTo(3.8f, 16.4f, 6.1f, 14.8f, 9f, 14.8f)
                curveTo(11.9f, 14.8f, 14.2f, 16.4f, 14.6f, 19.8f); close()
            }
            vStroke(1.8f) {
                moveTo(14.5f, 8f); lineTo(20.5f, 8f)
                moveTo(14.5f, 12f); lineTo(20.5f, 12f)
                moveTo(14.5f, 16f); lineTo(18.5f, 16f)
            }
        }

        /** 发现：罗盘（未选中）。IC-01-11 / IC-02-13 / IC-04-15 */
        val Discover = wxVector("Tab.Discover") {
            vStroke(1.7f) {
                circle(12f, 12f, 9f)
                moveTo(15.6f, 8.4f); lineTo(13.2f, 13.2f); lineTo(8.4f, 15.6f); lineTo(10.8f, 10.8f); close()
            }
        }

        /** 发现选中态指针（绿圆底由 WxTabBarItem 绘制，本矢量为白色指针）。IC-03-16 */
        val DiscoverActive = wxVector("Tab.DiscoverActive") {
            vFill {
                moveTo(15.6f, 8.4f); lineTo(13.2f, 13.2f); lineTo(8.4f, 15.6f); lineTo(10.8f, 10.8f); close()
            }
        }

        /** 我：人形（未选中）。IC-01-12 / IC-02-14 / IC-03-17 */
        val Me = wxVector("Tab.Me") {
            vStroke(1.7f) {
                circle(12f, 8f, 3.4f)
                moveTo(5f, 20.2f); curveTo(5.4f, 16.6f, 8.2f, 14.6f, 12f, 14.6f)
                curveTo(15.8f, 14.6f, 18.6f, 16.6f, 19f, 20.2f)
            }
        }

        /** 我选中态：绿色实心人形。IC-04-16 */
        val MeActive = wxVector("Tab.MeActive") {
            vFill { circle(12f, 8f, 3.6f) }
            vFill {
                moveTo(4.8f, 20.4f); curveTo(5.3f, 16.4f, 8.1f, 14.4f, 12f, 14.4f)
                curveTo(15.9f, 14.4f, 18.7f, 16.4f, 19.2f, 20.4f); close()
            }
        }
    }

    /* ============================================================ Nav 顶栏通用 */
    object Nav {
        /** 返回左箭头（24dp，线宽 2.0）。IC-05-16 / IC-06-01 / IC-07-01 / IC-08-08 / IC-09-01 / IC-10-01 / IC-11-01 */
        val Back = wxVector("Nav.Back") {
            vStroke(2.0f) { moveTo(15f, 5f); lineTo(8f, 12f); lineTo(15f, 19f) }
        }

        /** 搜索放大镜。IC-01-02 / IC-02-09 / IC-03-12 / IC-06-03 / IC-08-11 / IC-09-03 / IC-11-02 */
        val Search = wxVector("Nav.Search") {
            vStroke(1.8f) {
                circle(10.5f, 10.5f, 6.5f)
                moveTo(15.4f, 15.4f); lineTo(20f, 20f)
            }
        }

        /** 加号（无圆底）。 */
        val Plus = wxVector("Nav.Plus") {
            vStroke(1.8f) { moveTo(12f, 5f); lineTo(12f, 19f); moveTo(5f, 12f); lineTo(19f, 12f) }
        }

        /** 加号圆圈（01/02/03 顶栏右侧、06 顶栏）。IC-01-03 / IC-02-10 / IC-03-13 / IC-06-02 */
        val PlusCircle = wxVector("Nav.PlusCircle") {
            vStroke(1.8f) {
                circle(12f, 12f, 9f)
                moveTo(12f, 8f); lineTo(12f, 16f); moveTo(8f, 12f); lineTo(16f, 12f)
            }
        }

        /** 更多「•••」横向三点。IC-01-01 / IC-05-17 / IC-08-10 / IC-09-02 */
        val More = wxVector("Nav.More") {
            vFill { circle(6f, 12f, 1.7f); circle(12f, 12f, 1.7f); circle(18f, 12f, 1.7f) }
        }

        /** 顶栏左上两点「••」（01 聊天列表 IC-01-01；区别于三点 Nav.More，后者 05/08/09/11 仍用）。 */
        val MoreTwo = wxVector("Nav.MoreTwo") {
            vFill { circle(8f, 12f, 1.8f); circle(16f, 12f, 1.8f) }
        }

        /** 铃铛（08 顶栏）。IC-08-09 */
        val Bell = wxVector("Nav.Bell") {
            vStroke(1.8f) {
                moveTo(6f, 16.5f); lineTo(6f, 11f); curveTo(6f, 7.7f, 8.7f, 5.5f, 12f, 5.5f)
                curveTo(15.3f, 5.5f, 18f, 7.7f, 18f, 11f); lineTo(18f, 16.5f)
                lineTo(19.5f, 18.5f); lineTo(4.5f, 18.5f); close()
                moveTo(10f, 19.6f); curveTo(10.3f, 20.8f, 11.2f, 21.4f, 12f, 21.4f)
                curveTo(12.8f, 21.4f, 13.7f, 20.8f, 14f, 19.6f)
            }
        }

        /** 相机（08 搜索框右、07 发表）。IC-08-12 / IC-07-03 */
        val Camera = wxVector("Nav.Camera") {
            vStroke(1.8f) {
                roundRect(3f, 7f, 18f, 13f, 3f)
                circle(12f, 13.5f, 3.3f)
                moveTo(8.5f, 7f); lineTo(9.8f, 5f); lineTo(14.2f, 5f); lineTo(15.5f, 7f)
            }
        }

        /** 关闭 ✕（08 提示条）。IC-08-15 */
        val Close = wxVector("Nav.Close") {
            vStroke(2.0f) { moveTo(6f, 6f); lineTo(18f, 18f); moveTo(18f, 6f); lineTo(6f, 18f) }
        }

        /** 右箭头（通用，16dp）。IC-03-11 / IC-04-11 / IC-11-03 */
        val ChevronRight = wxVector("Nav.ChevronRight") {
            vStroke(1.8f) { moveTo(9f, 5f); lineTo(16f, 12f); lineTo(9f, 19f) }
        }

        /** 下拉箭头（06 筛选）。IC-06-04 */
        val ChevronDown = wxVector("Nav.ChevronDown") {
            vStroke(1.8f) { moveTo(5f, 9f); lineTo(12f, 16f); lineTo(19f, 9f) }
        }

        /** 相册（ScanPage 相册入口；无 11 页稿面，语义补全，24vp）。 */
        val Album = wxVector("Nav.Album") {
            vStroke(1.8f) {
                roundRect(3.5f, 5f, 17f, 14f, 2f)
                circle(8.6f, 9.4f, 1.5f)
                moveTo(4.5f, 17.2f); lineTo(9.6f, 12.2f); lineTo(13f, 15.2f)
                lineTo(15.4f, 13.2f); lineTo(19.5f, 17.2f)
            }
        }

        /** 手电筒（ScanPage 手电筒入口；语义补全）。 */
        val Flashlight = wxVector("Nav.Flashlight") {
            vStroke(1.8f) {
                moveTo(8f, 3.6f); lineTo(16f, 3.6f); lineTo(15f, 8.2f); lineTo(9f, 8.2f); close()
                moveTo(9.6f, 8.2f); lineTo(9.6f, 20.2f); lineTo(14.4f, 20.2f); lineTo(14.4f, 8.2f)
                moveTo(10.6f, 11.4f); lineTo(13.4f, 11.4f)
                moveTo(12f, 1.6f); lineTo(12f, 2.6f)
                moveTo(5.6f, 2.4f); lineTo(6.4f, 3.2f)
                moveTo(18.4f, 2.4f); lineTo(17.6f, 3.2f)
            }
        }
    }

    /* ============================================================ Contacts 通讯录彩色方块白字形 */
    object Contacts {
        /**
         * 新的朋友（实心重画）：实心半身人 + 右下白色圆形徽标，徽标内加号用 EvenOdd 镂空，
         * 透出底板橙色形成「白徽标 + 橙加号」。平涂、无描边。
         */
        val NewFriend = wxVector("Contacts.NewFriend") {
            vFill {
                circle(9.2f, 8.0f, 3.1f)
                moveTo(4.3f, 19.4f)
                curveTo(4.7f, 15.8f, 6.7f, 14.2f, 9.2f, 14.2f)
                curveTo(11.7f, 14.2f, 13.7f, 15.8f, 14.1f, 19.4f)
                close()
            }
            vFill(fillType = PathFillType.EvenOdd) {
                circle(17.0f, 16.8f, 3.7f)
                moveTo(16.55f, 15.1f); lineTo(17.45f, 15.1f); lineTo(17.45f, 16.35f)
                lineTo(18.7f, 16.35f); lineTo(18.7f, 17.25f); lineTo(17.45f, 17.25f)
                lineTo(17.45f, 18.5f); lineTo(16.55f, 18.5f); lineTo(16.55f, 17.25f)
                lineTo(15.3f, 17.25f); lineTo(15.3f, 16.35f); lineTo(16.55f, 16.35f)
                close()
            }
        }

        /**
         * 仅聊天的朋友（实心重画）：整块白色气泡（圆角矩形 + 左下小尾巴，仅共边不重叠），
         * 气泡内实心人用 EvenOdd 镂空，透出底板橙色。
         */
        val ChatOnlyFriend = wxVector("Contacts.ChatOnlyFriend") {
            vFill(fillType = PathFillType.EvenOdd) {
                roundRect(3.2f, 4.2f, 17.6f, 12.4f, 4.2f)
                moveTo(7.6f, 16.6f); lineTo(6.6f, 19.8f); lineTo(11.4f, 16.6f); close()
                circle(12.0f, 9.6f, 2.0f)
                moveTo(8.7f, 14.6f)
                curveTo(9.0f, 12.9f, 10.3f, 12.0f, 12.0f, 12.0f)
                curveTo(13.7f, 12.0f, 15.0f, 12.9f, 15.3f, 14.6f)
                close()
            }
        }

        /**
         * 群聊（实心重画）：前方一个较大的实心人（头 + 肩身），后方右上只露一个头与小肩，
         * 不是三个等权头；后层先画、前层后画形成遮挡层次。
         */
        val GroupChat = wxVector("Contacts.GroupChat") {
            vFill {
                circle(15.7f, 8.7f, 2.4f)
                moveTo(13.6f, 15.6f)
                curveTo(15.8f, 15.7f, 17.6f, 16.9f, 18.0f, 18.8f)
                lineTo(18.0f, 19.4f); lineTo(13.0f, 19.4f); close()
            }
            vFill {
                circle(8.8f, 8.3f, 3.1f)
                moveTo(3.8f, 19.4f)
                curveTo(4.2f, 15.9f, 6.2f, 14.3f, 8.8f, 14.3f)
                curveTo(11.4f, 14.3f, 13.4f, 15.9f, 13.8f, 19.4f)
                close()
            }
        }

        /**
         * 标签（实心重画）：实心吊牌，尖端朝左下、孔在右上。
         * 先画朝右的标准吊牌（孔在左），再整体旋转 +135°，使尖端指向 SW、孔指向 NE。
         */
        val Tag = wxVector("Contacts.Tag") {
            // 朝右实心吊牌（孔在左）；24×24 viewport，调用处 .size 缩放，颜色由 tint 决定。
            vFill(fillType = PathFillType.EvenOdd) {
                moveTo(4.6f, 7.6f); lineTo(12.6f, 7.6f); lineTo(20.4f, 12f)
                lineTo(12.6f, 16.4f); lineTo(4.6f, 16.4f)
                curveTo(4.0f, 16.4f, 3.6f, 16.0f, 3.6f, 15.4f)
                lineTo(3.6f, 8.6f); curveTo(3.6f, 8.0f, 4.0f, 7.6f, 4.6f, 7.6f)
                close()
                circle(7.6f, 12f, 1.7f)
            }
        }

        /**
         * 公众号（原「订阅号」，实心重画）：白色实心打开的书（左右两页 + 书脊），
         * 上方一条页面外弧。
         */
        val Subscription = wxVector("Contacts.Subscription") {
            // 页面外弧（书上方的弧形页边）
            vStroke(1.5f) {
                moveTo(6.2f, 6.0f)
                curveTo(8.2f, 4.4f, 10.2f, 4.0f, 12f, 4.5f)
                curveTo(13.8f, 4.0f, 15.8f, 4.4f, 17.8f, 6.0f)
            }
            // 左页
            vFill {
                moveTo(12f, 8.6f)
                curveTo(9.9f, 7.3f, 7.3f, 7.0f, 4.7f, 7.5f)
                lineTo(4.7f, 17.4f)
                curveTo(7.3f, 16.9f, 9.9f, 17.2f, 12f, 18.5f)
                close()
            }
            // 右页
            vFill {
                moveTo(12f, 8.6f)
                curveTo(14.1f, 7.3f, 16.7f, 7.0f, 19.3f, 7.5f)
                lineTo(19.3f, 17.4f)
                curveTo(16.7f, 16.9f, 14.1f, 17.2f, 12f, 18.5f)
                close()
            }
        }

        /** 公众号语义别名（文案已由「订阅号」改为「公众号」）。 */
        val OfficialAccount: ImageVector = Subscription

        /**
         * 服务号（原「服务通知」，实心重画）：两个实心菱形左右相接（在中线轻微重叠成连体）。
         */
        val ServiceNotify = wxVector("Contacts.ServiceNotify") {
            vFill {
                moveTo(8.7f, 6.4f); lineTo(13.2f, 12f); lineTo(8.7f, 17.6f); lineTo(4.2f, 12f); close()
                moveTo(15.3f, 6.4f); lineTo(19.8f, 12f); lineTo(15.3f, 17.6f); lineTo(10.8f, 12f); close()
            }
        }

        /** 服务号语义别名（文案已由「服务通知」改为「服务号」）。 */
        val ServiceAccount: ImageVector = ServiceNotify

        /**
         * 企业联系人（实心重画）：白色气泡内实心人（人用 EvenOdd 镂空透出底板蓝），
         * 气泡带左下小尾巴。
         */
        val Enterprise = wxVector("Contacts.Enterprise") {
            vFill(fillType = PathFillType.EvenOdd) {
                roundRect(3.4f, 4.4f, 17.2f, 11.8f, 4.0f)
                moveTo(7.4f, 16.2f); lineTo(6.4f, 19.6f); lineTo(11.0f, 16.2f); close()
                circle(12.0f, 9.7f, 2.0f)
                moveTo(8.8f, 14.4f)
                curveTo(9.1f, 12.8f, 10.4f, 12.0f, 12.0f, 12.0f)
                curveTo(13.6f, 12.0f, 14.9f, 12.8f, 15.2f, 14.4f)
                close()
            }
        }
    }

    /* ============================================================ Discover 发现彩色线性 */
    object Discover {
        /** 动态：同心圆环（单色版；彩色版见 WxBrandIcons.WxDiscoverMomentsIcon）。IC-03-01 */
        val Moments = wxVector("Discover.Moments") {
            vStroke(1.6f) {
                circle(12f, 12f, 9f)
                circle(12f, 12f, 5.4f)
                moveTo(12f, 3f); lineTo(12f, 6.6f)
                moveTo(12f, 17.4f); lineTo(12f, 21f)
                moveTo(3f, 12f); lineTo(6.6f, 12f)
                moveTo(17.4f, 12f); lineTo(21f, 12f)
            }
        }

        /** 短视频：橙色双环/蝶形。IC-03-02 */
        val ShortVideo = wxVector("Discover.ShortVideo") {
            vStroke(1.8f) {
                roundRect(2.4f, 5.4f, 10.2f, 13.2f, 6.6f)
                roundRect(11.4f, 5.4f, 10.2f, 13.2f, 6.6f)
            }
        }

        /** 直播：红圈 + 中心点。IC-03-03 */
        val Live = wxVector("Discover.Live") {
            vStroke(1.8f) { circle(12f, 12f, 8f) }
            vFill { circle(12f, 12f, 2.6f) }
        }

        /** 扫一扫：蓝框 + 四角标 + 中横线。IC-03-04 */
        val Scan = wxVector("Discover.Scan") {
            vStroke(1.8f) {
                moveTo(4f, 9f); lineTo(4f, 6.5f); curveTo(4f, 5.1f, 5.1f, 4f, 6.5f, 4f); lineTo(9f, 4f)
                moveTo(15f, 4f); lineTo(17.5f, 4f); curveTo(18.9f, 4f, 20f, 5.1f, 20f, 6.5f); lineTo(20f, 9f)
                moveTo(20f, 15f); lineTo(20f, 17.5f); curveTo(20f, 18.9f, 18.9f, 20f, 17.5f, 20f); lineTo(15f, 20f)
                moveTo(9f, 20f); lineTo(6.5f, 20f); curveTo(5.1f, 20f, 4f, 18.9f, 4f, 17.5f); lineTo(4f, 15f)
                moveTo(8f, 12f); lineTo(16f, 12f)
            }
        }

        /** 听一听：红音符。IC-03-05 */
        val Listen = wxVector("Discover.Listen") {
            vStroke(1.8f) {
                moveTo(9f, 18f); lineTo(9f, 6.5f); lineTo(19f, 4.5f); lineTo(19f, 16f)
            }
            vFill { circle(7.2f, 18f, 2.4f); circle(17.2f, 16f, 2.4f) }
        }

        /** 推荐：黄六边形花。IC-03-06 */
        val Recommend = wxVector("Discover.Recommend") {
            vStroke(1.7f) {
                moveTo(12.00f, 2.30f); lineTo(13.65f, 8.03f); lineTo(18.86f, 5.14f); lineTo(15.97f, 10.35f); lineTo(21.70f, 12.00f); lineTo(15.97f, 13.65f); lineTo(18.86f, 18.86f); lineTo(13.65f, 15.97f); lineTo(12.00f, 21.70f); lineTo(10.35f, 15.97f); lineTo(5.14f, 18.86f); lineTo(8.03f, 13.65f); lineTo(2.30f, 12.00f); lineTo(8.03f, 10.35f); lineTo(5.14f, 5.14f); lineTo(10.35f, 8.03f); close()
                circle(12f, 12f, 2.7f)
            }
        }

        /** 搜索：红色放射星芒。IC-03-07 */
        val Search = wxVector("Discover.Search") {
            vStroke(2.0f) {
                moveTo(12f, 3.6f); lineTo(12f, 7f)
                moveTo(12f, 17f); lineTo(12f, 20.4f)
                moveTo(3.6f, 12f); lineTo(7f, 12f)
                moveTo(17f, 12f); lineTo(20.4f, 12f)
                moveTo(6.1f, 6.1f); lineTo(8.5f, 8.5f)
                moveTo(15.5f, 15.5f); lineTo(17.9f, 17.9f)
                moveTo(17.9f, 6.1f); lineTo(15.5f, 8.5f)
                moveTo(8.5f, 15.5f); lineTo(6.1f, 17.9f)
            }
        }

        /** 附近的人：蓝双人。IC-03-08 */
        val Nearby = wxVector("Discover.Nearby") {
            vStroke(1.7f) {
                circle(9f, 8f, 2.9f)
                moveTo(4.6f, 18.5f); curveTo(5f, 15.8f, 6.8f, 14.3f, 9f, 14.3f)
                curveTo(11.2f, 14.3f, 13f, 15.8f, 13.4f, 18.5f)
                circle(16f, 9f, 2.3f)
                moveTo(15f, 14.4f); curveTo(17.1f, 14.6f, 18.8f, 16f, 19.2f, 18.3f)
            }
        }

        /** 游戏：多彩菱形方块（单色版；彩色版 WxBrandIcons.WxDiscoverGameIcon）。IC-03-09 */
        val Game = wxVector("Discover.Game") {
            vStroke(1.6f) {
                moveTo(12f, 3f); lineTo(20f, 7.5f); lineTo(20f, 16.5f); lineTo(12f, 21f)
                lineTo(4f, 16.5f); lineTo(4f, 7.5f); close()
                moveTo(4f, 7.5f); lineTo(12f, 12f); lineTo(20f, 7.5f)
                moveTo(12f, 12f); lineTo(12f, 21f)
            }
        }

        /** 小程序：紫 S 弧 + 圆。IC-03-10 */
        val MiniProgram = wxVector("Discover.MiniProgram") {
            vStroke(1.7f) {
                circle(12f, 12f, 9f)
                moveTo(15.2f, 9.4f); curveTo(15.2f, 7.9f, 13.8f, 7.4f, 12f, 7.4f)
                curveTo(10.4f, 7.4f, 9.4f, 8.2f, 9.4f, 9.3f)
                curveTo(9.4f, 10.5f, 10.9f, 10.8f, 12.4f, 11.2f)
                curveTo(13.9f, 11.6f, 15f, 12.2f, 15f, 13.5f)
                curveTo(15f, 14.8f, 13.7f, 15.6f, 12f, 15.6f)
                curveTo(10.3f, 15.6f, 9f, 14.9f, 9f, 13.6f)
            }
        }
    }

    /* ============================================================ Me 我 */
    object Me {
        /** 服务：绿圆 + 勾。IC-04-01 */
        val Service = wxVector("Me.Service") {
            vStroke(1.8f) {
                circle(12f, 12f, 9f)
                moveTo(8f, 12.4f); lineTo(10.8f, 15.2f); lineTo(16.4f, 9.6f)
            }
        }

        /** 收藏：彩色立方（单色版；彩色版 WxBrandIcons.WxMeFavoritesCube）。IC-04-02 */
        val Favorites = wxVector("Me.Favorites") {
            vStroke(1.6f) {
                moveTo(12f, 3f); lineTo(20f, 7.5f); lineTo(20f, 16.5f); lineTo(12f, 21f)
                lineTo(4f, 16.5f); lineTo(4f, 7.5f); close()
                moveTo(4f, 7.5f); lineTo(12f, 12f); lineTo(20f, 7.5f)
                moveTo(12f, 12f); lineTo(12f, 21f)
            }
        }

        /** 动态：蓝框山（稿面「朋友圈」）。IC-04-03 */
        val Moments = wxVector("Me.Moments") {
            vStroke(1.7f) {
                roundRect(3f, 5f, 18f, 14f, 2f)
                moveTo(6f, 16.5f); lineTo(10f, 11.5f); lineTo(13f, 14.5f); lineTo(15f, 12.5f); lineTo(18f, 16.5f)
                circle(16.2f, 9.2f, 1.2f)
            }
        }

        /** 作品：蓝色叠层。IC-04-04 */
        val Works = wxVector("Me.Works") {
            vStroke(1.7f) {
                roundRect(4f, 8f, 13f, 12f, 2f)
                roundRect(8f, 4f, 13f, 12f, 2f)
            }
        }

        /** 小店与卡包：红袋。IC-04-05 */
        val ShopBag = wxVector("Me.ShopBag") {
            vStroke(1.7f) {
                moveTo(5f, 8.5f); lineTo(19f, 8.5f); lineTo(18f, 20f); lineTo(6f, 20f); close()
                moveTo(9f, 8.5f); lineTo(9f, 6.5f); curveTo(9f, 4.8f, 10.3f, 3.8f, 12f, 3.8f)
                curveTo(13.7f, 3.8f, 15f, 4.8f, 15f, 6.5f); lineTo(15f, 8.5f)
            }
        }

        /** 表情：黄笑脸。IC-04-06 */
        val Emoji = wxVector("Me.Emoji") {
            vStroke(1.7f) {
                circle(12f, 12f, 9f)
                moveTo(9f, 9.5f); lineTo(9.01f, 9.5f)
                moveTo(15f, 9.5f); lineTo(15.01f, 9.5f)
                moveTo(8.4f, 14.4f); curveTo(9.6f, 16.2f, 14.4f, 16.2f, 15.6f, 14.4f)
            }
        }

        /** 设置：灰齿轮。IC-04-07 */
        val Settings = wxVector("Me.Settings") {
            vStroke(1.7f) {
                circle(12f, 12f, 8.4f)
                circle(12f, 12f, 3.2f)
                moveTo(12f, 3.6f); lineTo(12f, 5.6f)
                moveTo(12f, 18.4f); lineTo(12f, 20.4f)
                moveTo(3.6f, 12f); lineTo(5.6f, 12f)
                moveTo(18.4f, 12f); lineTo(20.4f, 12f)
                moveTo(6.1f, 6.1f); lineTo(7.5f, 7.5f)
                moveTo(16.5f, 16.5f); lineTo(17.9f, 17.9f)
                moveTo(17.9f, 6.1f); lineTo(16.5f, 7.5f)
                moveTo(7.5f, 16.5f); lineTo(6.1f, 17.9f)
            }
        }

        /** 二维码：四格。IC-04-08（16dp 调用） */
        val QrCode = wxVector("Me.QrCode") {
            vStroke(1.7f) {
                roundRect(3.5f, 3.5f, 6f, 6f, 1f)
                roundRect(14.5f, 3.5f, 6f, 6f, 1f)
                roundRect(3.5f, 14.5f, 6f, 6f, 1f)
            }
            vFill {
                roundRect(5.2f, 5.2f, 2.6f, 2.6f, 0.5f)
                roundRect(16.2f, 5.2f, 2.6f, 2.6f, 0.5f)
                roundRect(5.2f, 16.2f, 2.6f, 2.6f, 0.5f)
                circle(15.2f, 15.2f, 0.9f)
                circle(17.6f, 15.2f, 0.9f)
                circle(15.2f, 17.6f, 0.9f)
                circle(17.6f, 17.6f, 0.9f)
                circle(19.4f, 19.4f, 0.9f)
            }
        }

        /** 「我」页状态胶囊右侧圆钮内部弧形 glyph（IC-04-10，右上开口 270° 粗 C 弧，1.9dp 圆头）。 */
        val StatusArc = wxVector("Me.StatusArc") {
            vStroke(1.9f) {
                // 圆心 (12,12)、r=7.4；自 3 点方向顺时针经 6/9 点到 12 点，开口在右上象限
                moveTo(19.4f, 12f)
                curveTo(19.4f, 16.087f, 16.087f, 19.4f, 12f, 19.4f)
                curveTo(7.913f, 19.4f, 4.6f, 16.087f, 4.6f, 12f)
                curveTo(4.6f, 7.913f, 7.913f, 4.6f, 12f, 4.6f)
            }
        }

        /* ============================================================
         * 我页 D9 细线描边系列（A 版设计图 local-1200x1246.png，24vp，圆头/圆角）。
         * 与上方旧版实心/单色 Me.* 并存：旧 MePage/登录设置合集/DiscoverScan 仍引用旧 val，勿删；
         * 新 profile/ 我页只引用本组 *Line。全部 vStroke 描边（眼睛等细节也用描边圆，不使用 vFill），
         * 颜色由调用处 Icon(tint = WxColor.*) 统一着色，矢量内不写死品牌色。
         * ============================================================ */

        /** 服务（A 版）：绿色描边对话气泡 + 粗描边对勾（气泡左下小尾巴）。 */
        val ServiceLine = wxVector("Me.ServiceLine") {
            vStroke(1.8f) {
                moveTo(12f, 3.4f)
                curveTo(16.7f, 3.4f, 20.4f, 6.9f, 20.4f, 11.1f)
                curveTo(20.4f, 15.3f, 16.9f, 18.4f, 12.2f, 18.4f)
                curveTo(10.7f, 18.4f, 9.3f, 18.1f, 8.0f, 17.5f)
                lineTo(5.4f, 19.0f)
                lineTo(6.0f, 16.4f)
                curveTo(4.4f, 15.1f, 3.6f, 13.2f, 3.6f, 11.1f)
                curveTo(3.6f, 6.9f, 7.3f, 3.4f, 12f, 3.4f)
                close()
            }
            vStroke(2.3f) {
                moveTo(8.3f, 11.9f); lineTo(10.9f, 14.4f); lineTo(16.3f, 9.2f)
            }
        }

        /** 收藏（A 版）：等轴测立方体线框（顶菱 + 左右面 + 中棱），单色主题描边。 */
        val FavoriteCubeLine = wxVector("Me.FavoriteCubeLine") {
            vStroke(1.7f) {
                moveTo(12f, 3.2f); lineTo(20f, 7.3f); lineTo(20f, 16.4f)
                lineTo(12f, 20.6f); lineTo(4f, 16.4f); lineTo(4f, 7.3f); close()
                moveTo(4f, 7.3f); lineTo(12f, 11.4f); lineTo(20f, 7.3f)
                moveTo(12f, 3.2f); lineTo(12f, 11.4f)
                moveTo(12f, 11.4f); lineTo(12f, 20.6f)
            }
        }

        /** 朋友圈（A 版）：圆角图片框 + 双峰折线（A 版无太阳圆点）。 */
        val MomentsLine = wxVector("Me.MomentsLine") {
            vStroke(1.7f) {
                roundRect(3.2f, 5.2f, 17.6f, 13.6f, 2.2f)
                moveTo(5.4f, 16.6f); lineTo(9.7f, 11.7f); lineTo(12.5f, 14.5f)
                lineTo(14.5f, 12.5f); lineTo(18.6f, 16.6f)
            }
        }

        /** 作品（A 版）：三层错位圆角方块，前层完整、后两层只露顶/右边。 */
        val WorksLine = wxVector("Me.WorksLine") {
            vStroke(1.7f) {
                moveTo(9.8f, 4.0f); lineTo(17.4f, 4.0f)
                curveTo(18.6f, 4.0f, 19.2f, 4.7f, 19.2f, 5.9f)
                lineTo(19.2f, 14.6f)
                moveTo(7.5f, 6.6f); lineTo(15.1f, 6.6f)
                curveTo(16.3f, 6.6f, 16.9f, 7.3f, 16.9f, 8.5f)
                lineTo(16.9f, 17.2f)
                roundRect(3.4f, 9.2f, 11.2f, 11.2f, 1.8f)
            }
        }

        /** 小店与卡包（A 版）：波浪遮阳棚（三瓣下摆）+ 下方微笑弧。 */
        val ShopAwningLine = wxVector("Me.ShopAwningLine") {
            vStroke(1.7f) {
                moveTo(6.4f, 7.0f); lineTo(17.6f, 7.0f)
                curveTo(17.9f, 7.0f, 18.2f, 7.3f, 18.5f, 8.2f)
                lineTo(19.4f, 11.4f)
                curveTo(19.4f, 13.5f, 14.47f, 13.5f, 14.47f, 11.4f)
                curveTo(14.47f, 13.5f, 9.53f, 13.5f, 9.53f, 11.4f)
                curveTo(9.53f, 13.5f, 4.6f, 13.5f, 4.6f, 11.4f)
                lineTo(5.5f, 8.2f)
                curveTo(5.8f, 7.3f, 6.1f, 7.0f, 6.4f, 7.0f)
                close()
                moveTo(7.6f, 16.2f)
                curveTo(8.8f, 19.0f, 15.2f, 19.0f, 16.4f, 16.2f)
            }
        }

        /** 表情（A 版）：圆脸 + 描边双眼 + 开口笑（直上沿 + U 形下弧）。 */
        val EmojiGrinLine = wxVector("Me.EmojiGrinLine") {
            vStroke(1.7f) {
                circle(12f, 12f, 8.8f)
                circle(9.0f, 9.7f, 1.15f)
                circle(15.0f, 9.7f, 1.15f)
                moveTo(8.1f, 13.7f); lineTo(15.9f, 13.7f)
                curveTo(15.5f, 16.5f, 13.9f, 17.7f, 12f, 17.7f)
                curveTo(10.1f, 17.7f, 8.5f, 16.5f, 8.1f, 13.7f)
            }
        }

        /** 设置（A 版）：八齿齿轮轮廓 + 中心圆孔（极坐标生成，圆头圆角）。 */
        val SettingsGearLine = wxVector("Me.SettingsGearLine") {
            vStroke(1.7f) {
                val cx = 12f
                val cy = 12f
                val ro = 9.4f
                val ri = 7.2f
                val teeth = 8
                val step = 2.0 * kotlin.math.PI / teeth
                val w = 0.17
                val g = 0.10
                var first = true
                for (i in 0 until teeth) {
                    val th = -kotlin.math.PI / 2.0 + i * step
                    val pts = arrayOf(
                        th - w to ro,
                        th + w to ro,
                        th + w + g to ri,
                        th + step - w - g to ri,
                    )
                    pts.forEach { (a, r) ->
                        val x = cx + (r * kotlin.math.cos(a)).toFloat()
                        val y = cy + (r * kotlin.math.sin(a)).toFloat()
                        if (first) {
                            moveTo(x, y); first = false
                        } else {
                            lineTo(x, y)
                        }
                    }
                }
                close()
                circle(12f, 12f, 2.7f)
            }
        }

        /** 头部二维码（A 版描边化）：三个圆角定位角 + 描边模块点，纯 stroke。 */
        val ProfileQrLine = wxVector("Me.ProfileQrLine") {
            vStroke(1.6f) {
                roundRect(3.4f, 3.4f, 5.6f, 5.6f, 1.2f)
                roundRect(15.0f, 3.4f, 5.6f, 5.6f, 1.2f)
                roundRect(3.4f, 15.0f, 5.6f, 5.6f, 1.2f)
                circle(6.2f, 6.2f, 1.0f)
                circle(17.8f, 6.2f, 1.0f)
                circle(6.2f, 17.8f, 1.0f)
                moveTo(15.2f, 15.2f); lineTo(15.2f, 17.4f)
                moveTo(17.4f, 15.2f); lineTo(19.4f, 15.2f)
                circle(17.9f, 17.9f, 0.9f)
            }
        }
    }

    /* ============================================================ Wallet 服务页网格 */
    object Wallet {
        /** 收付款：白色扫码框。IC-05-01 */
        val ScanFrame = wxVector("Wallet.ScanFrame") {
            vStroke(2.0f) {
                moveTo(4f, 9f); lineTo(4f, 6.5f); curveTo(4f, 5.1f, 5.1f, 4f, 6.5f, 4f); lineTo(9f, 4f)
                moveTo(15f, 4f); lineTo(17.5f, 4f); curveTo(18.9f, 4f, 20f, 5.1f, 20f, 6.5f); lineTo(20f, 9f)
                moveTo(20f, 15f); lineTo(20f, 17.5f); curveTo(20f, 18.9f, 18.9f, 20f, 17.5f, 20f); lineTo(15f, 20f)
                moveTo(9f, 20f); lineTo(6.5f, 20f); curveTo(5.1f, 20f, 4f, 18.9f, 4f, 17.5f); lineTo(4f, 15f)
                moveTo(8f, 12f); lineTo(16f, 12f)
            }
        }

        /** 钱包：白色钱包。IC-05-02 */
        val Wallet = wxVector("Wallet.Wallet") {
            vStroke(1.9f) {
                moveTo(4f, 7.5f); lineTo(18f, 7.5f); curveTo(19.1f, 7.5f, 20f, 8.4f, 20f, 9.5f)
                lineTo(20f, 17f); curveTo(20f, 18.1f, 19.1f, 19f, 18f, 19f); lineTo(5f, 19f)
                curveTo(3.9f, 19f, 3f, 18.1f, 3f, 17f); lineTo(3f, 9f); curveTo(3f, 8.1f, 3.4f, 7.5f, 4f, 7.5f)
                moveTo(15f, 12f); lineTo(20f, 12f); lineTo(20f, 15.5f); lineTo(15f, 15.5f)
                curveTo(13.9f, 15.5f, 13f, 14.7f, 13f, 13.75f); curveTo(13f, 12.8f, 13.9f, 12f, 15f, 12f)
            }
            vFill { circle(16.6f, 13.75f, 0.9f) }
        }

        /** 信用卡还款。IC-05-03 */
        val CreditCard = wxVector("Wallet.CreditCard") {
            vStroke(1.9f) {
                moveTo(20.4f, 13.6f); lineTo(20.4f, 6.6f)
                curveTo(20.4f, 5.6f, 19.6f, 4.8f, 18.6f, 4.8f)
                lineTo(5.4f, 4.8f)
                curveTo(4.4f, 4.8f, 3.6f, 5.6f, 3.6f, 6.6f)
                lineTo(3.6f, 17.4f)
                curveTo(3.6f, 18.4f, 4.4f, 19.2f, 5.4f, 19.2f)
                lineTo(15.2f, 19.2f)
            }
            vFill {
                roundRect(5.4f, 9.0f, 13.2f, 2.3f, 1.15f)
                moveTo(15.0f, 14.6f); lineTo(20.6f, 14.6f); lineTo(20.6f, 19.4f); close()
            }
        }

        /** 理财通：水滴 + 菱。IC-05-04 */
        val Finance = wxVector("Wallet.Finance") {
            vStroke(3.4f) {
                moveTo(6.77f, 6.77f); lineTo(6.33f, 7.24f); lineTo(5.94f, 7.76f); lineTo(5.59f, 8.30f); lineTo(5.29f, 8.87f); lineTo(5.05f, 9.47f); lineTo(4.85f, 10.08f); lineTo(4.71f, 10.72f); lineTo(4.63f, 11.36f); lineTo(4.60f, 12.00f); lineTo(4.63f, 12.64f); lineTo(4.71f, 13.28f); lineTo(4.85f, 13.92f); lineTo(5.05f, 14.53f); lineTo(5.29f, 15.13f); lineTo(5.59f, 15.70f); lineTo(5.94f, 16.24f); lineTo(6.33f, 16.76f); lineTo(6.77f, 17.23f); lineTo(7.24f, 17.67f); lineTo(7.76f, 18.06f); lineTo(8.30f, 18.41f); lineTo(8.87f, 18.71f); lineTo(9.47f, 18.95f); lineTo(10.08f, 19.15f); lineTo(10.72f, 19.29f); lineTo(11.36f, 19.37f); lineTo(12.00f, 19.40f); lineTo(12.64f, 19.37f); lineTo(13.28f, 19.29f); lineTo(13.92f, 19.15f); lineTo(14.53f, 18.95f); lineTo(15.13f, 18.71f); lineTo(15.70f, 18.41f); lineTo(16.24f, 18.06f); lineTo(16.76f, 17.67f); lineTo(17.23f, 17.23f); lineTo(17.67f, 16.76f); lineTo(18.06f, 16.24f); lineTo(18.41f, 15.70f); lineTo(18.71f, 15.13f); lineTo(18.95f, 14.53f); lineTo(19.15f, 13.92f); lineTo(19.29f, 13.28f); lineTo(19.37f, 12.64f); lineTo(19.40f, 12.00f); lineTo(19.37f, 11.36f); lineTo(19.29f, 10.72f); lineTo(19.15f, 10.08f); lineTo(18.95f, 9.47f); lineTo(18.71f, 8.87f); lineTo(18.41f, 8.30f); lineTo(18.06f, 7.76f); lineTo(17.67f, 7.24f); lineTo(17.23f, 6.77f)
            }
            vFill {
                moveTo(12f, 10.1f); lineTo(13.9f, 12f); lineTo(12f, 13.9f); lineTo(10.1f, 12f); close()
            }
        }

        /** 保险服务：盾 + 勾。IC-05-05 */
        val Insurance = wxVector("Wallet.Insurance") {
            vStroke(1.9f) {
                moveTo(12f, 3.6f)
                curveTo(15.7f, 3.6f, 18.4f, 5.1f, 18.4f, 7.1f)
                lineTo(18.4f, 11.4f)
                curveTo(18.4f, 15.5f, 15.7f, 18.5f, 12f, 19.9f)
                curveTo(8.3f, 18.5f, 5.6f, 15.5f, 5.6f, 11.4f)
                lineTo(5.6f, 7.1f)
                curveTo(5.6f, 5.1f, 8.3f, 3.6f, 12f, 3.6f)
            }
            vFill { circle(12f, 9.4f, 1.7f) }
            vStroke(1.9f) {
                moveTo(8.3f, 15.8f)
                curveTo(8.7f, 13.5f, 10.2f, 12.5f, 12f, 12.5f)
                curveTo(13.8f, 12.5f, 15.3f, 13.5f, 15.7f, 15.8f)
            }
        }

        /** 手机充值：手机 + ¥。IC-05-06 */
        val PhoneRecharge = wxVector("Wallet.PhoneRecharge") {
            vStroke(1.7f) {
                roundRect(7f, 3f, 10f, 18f, 2.2f)
                moveTo(10f, 9f); lineTo(12f, 11.6f); lineTo(14f, 9f)
                moveTo(12f, 11.6f); lineTo(12f, 16f)
                moveTo(10.4f, 13.4f); lineTo(13.6f, 13.4f)
                moveTo(10.4f, 15f); lineTo(13.6f, 15f)
            }
        }

        /** 生活缴费：圆勾。IC-05-07 */
        val Utility = wxVector("Wallet.Utility") {
            vStroke(1.8f) {
                circle(12f, 12f, 8.6f)
                moveTo(8.2f, 12.4f); lineTo(10.8f, 15f); lineTo(16f, 9.6f)
            }
        }

        /** 积分充值：云。IC-05-08 */
        val Points = wxVector("Wallet.Points") {
            vFill(fillType = PathFillType.EvenOdd) {
                            moveTo(8.69f, 1.8f)
                            lineTo(5.38f, 4.56f)
                            lineTo(4.28f, 6.76f)
                            lineTo(4.28f, 8.97f)
                            lineTo(2.08f, 13.38f)
                            lineTo(2.08f, 16.13f)
                            lineTo(4.28f, 18.89f)
                            lineTo(4.28f, 20.54f)
                            lineTo(6.49f, 22.2f)
                            lineTo(9.24f, 22.2f)
                            lineTo(9.79f, 21.65f)
                            lineTo(16.96f, 22.2f)
                            lineTo(18.06f, 21.1f)
                            lineTo(18.62f, 21.1f)
                            lineTo(19.17f, 18.89f)
                            lineTo(21.37f, 17.24f)
                            lineTo(21.37f, 12.83f)
                            lineTo(20.82f, 12.28f)
                            lineTo(20.82f, 11.17f)
                            lineTo(19.17f, 9.52f)
                            lineTo(19.17f, 7.31f)
                            lineTo(18.62f, 6.76f)
                            lineTo(18.62f, 5.66f)
                            lineTo(18.06f, 4.56f)
                            lineTo(14.76f, 1.8f)
                            lineTo(13.1f, 1.8f)
                            lineTo(12.55f, 1.25f)
                            close()
                            moveTo(10.35f, 2.9f)
                            lineTo(13.1f, 2.9f)
                            lineTo(15.31f, 4.01f)
                            lineTo(15.86f, 5.11f)
                            lineTo(16.96f, 5.66f)
                            lineTo(16.96f, 6.76f)
                            lineTo(17.51f, 7.31f)
                            lineTo(17.51f, 9.52f)
                            lineTo(19.17f, 11.72f)
                            lineTo(19.17f, 12.83f)
                            lineTo(19.72f, 13.38f)
                            lineTo(19.72f, 15.03f)
                            lineTo(18.62f, 16.13f)
                            lineTo(16.96f, 15.58f)
                            lineTo(16.96f, 16.13f)
                            lineTo(15.86f, 16.69f)
                            lineTo(18.06f, 18.34f)
                            lineTo(18.06f, 18.89f)
                            lineTo(15.86f, 20.54f)
                            lineTo(14.21f, 20.54f)
                            lineTo(12.0f, 18.89f)
                            lineTo(9.79f, 20.54f)
                            lineTo(7.59f, 20.54f)
                            lineTo(5.94f, 18.89f)
                            lineTo(5.94f, 18.34f)
                            lineTo(7.04f, 17.24f)
                            lineTo(7.04f, 16.13f)
                            lineTo(6.49f, 15.58f)
                            lineTo(4.28f, 15.58f)
                            lineTo(3.73f, 15.03f)
                            lineTo(4.28f, 11.72f)
                            lineTo(5.94f, 9.52f)
                            lineTo(5.94f, 7.31f)
                            lineTo(7.04f, 6.21f)
                            lineTo(7.59f, 4.56f)
                            close()
                        }
        }

        /** 城市服务：楼宇 + 弧。IC-05-09 */
        val City = wxVector("Wallet.City") {
            vStroke(1.7f) {
                moveTo(4f, 20f); lineTo(4f, 10f); lineTo(9f, 10f); lineTo(9f, 20f)
                moveTo(9f, 20f); lineTo(9f, 6f); lineTo(15f, 6f); lineTo(15f, 20f)
                moveTo(15f, 20f); lineTo(15f, 13f); lineTo(20f, 13f); lineTo(20f, 20f)
                moveTo(3f, 20f); lineTo(21f, 20f)
                moveTo(6.4f, 13f); lineTo(6.4f, 13.01f); moveTo(6.4f, 16f); lineTo(6.4f, 16.01f)
                moveTo(12f, 9f); lineTo(12f, 9.01f); moveTo(12f, 12f); lineTo(12f, 12.01f)
            }
        }

        /** 公益：五瓣花。IC-05-10 */
        val Charity = wxVector("Wallet.Charity") {
            vFill {
                circle(12f, 5.15f, 4.35f)
                circle(18.52f, 9.88f, 4.35f)
                circle(16.03f, 17.54f, 4.35f)
                circle(7.97f, 17.54f, 4.35f)
                circle(5.48f, 9.88f, 4.35f)
            }
        }

        /** 医疗健康：急救箱 +。IC-05-11 */
        val Medical = wxVector("Wallet.Medical") {
            vStroke(1.8f) {
                moveTo(9f, 7f); lineTo(9f, 5f); lineTo(15f, 5f); lineTo(15f, 7f)
                roundRect(4f, 7f, 16f, 13f, 2.5f)
                moveTo(12f, 10.5f); lineTo(12f, 16.5f)
                moveTo(8.5f, 13.5f); lineTo(15.5f, 13.5f)
            }
        }

        /** 出行服务：圆 + 纸飞机。IC-05-12 */
        val Travel = wxVector("Wallet.Travel") {
            vFill(fillType = PathFillType.EvenOdd) {
                            moveTo(20.06f, 3.4f)
                            lineTo(18.99f, 3.4f)
                            lineTo(17.38f, 4.48f)
                            lineTo(16.3f, 4.48f)
                            lineTo(15.22f, 5.55f)
                            lineTo(14.15f, 5.55f)
                            lineTo(12.54f, 6.62f)
                            lineTo(9.85f, 7.16f)
                            lineTo(6.62f, 8.78f)
                            lineTo(6.62f, 10.39f)
                            lineTo(8.24f, 10.39f)
                            lineTo(12.0f, 12.0f)
                            lineTo(12.54f, 14.15f)
                            lineTo(13.08f, 14.69f)
                            lineTo(13.08f, 16.84f)
                            lineTo(13.61f, 17.38f)
                            lineTo(14.69f, 17.38f)
                            lineTo(15.22f, 15.22f)
                            lineTo(16.84f, 13.08f)
                            lineTo(17.91f, 8.78f)
                            lineTo(20.6f, 3.94f)
                            close()
                            moveTo(15.76f, 7.16f)
                            lineTo(16.3f, 7.7f)
                            lineTo(16.3f, 9.31f)
                            lineTo(15.76f, 10.39f)
                            lineTo(14.69f, 11.46f)
                            lineTo(14.15f, 11.46f)
                            lineTo(13.61f, 10.39f)
                            lineTo(12.0f, 9.31f)
                            lineTo(12.0f, 8.78f)
                            close()
                            moveTo(10.92f, 1.25f)
                            lineTo(10.39f, 1.79f)
                            lineTo(8.78f, 1.79f)
                            lineTo(8.24f, 2.33f)
                            lineTo(6.09f, 2.86f)
                            lineTo(3.4f, 5.55f)
                            lineTo(1.79f, 8.24f)
                            lineTo(1.79f, 9.85f)
                            lineTo(1.25f, 10.39f)
                            lineTo(1.25f, 13.08f)
                            lineTo(1.79f, 13.61f)
                            lineTo(1.79f, 15.76f)
                            lineTo(2.86f, 17.91f)
                            lineTo(6.09f, 21.14f)
                            lineTo(8.24f, 21.67f)
                            lineTo(8.78f, 22.21f)
                            lineTo(14.15f, 22.21f)
                            lineTo(17.91f, 20.6f)
                            lineTo(20.6f, 17.91f)
                            lineTo(21.67f, 15.76f)
                            lineTo(22.21f, 10.92f)
                            lineTo(21.67f, 10.39f)
                            lineTo(21.67f, 8.78f)
                            lineTo(20.6f, 7.7f)
                            lineTo(20.06f, 8.78f)
                            lineTo(20.06f, 14.69f)
                            lineTo(15.76f, 19.52f)
                            lineTo(14.69f, 20.06f)
                            lineTo(13.08f, 20.06f)
                            lineTo(12.54f, 20.6f)
                            lineTo(10.39f, 20.6f)
                            lineTo(9.85f, 20.06f)
                            lineTo(7.16f, 19.52f)
                            lineTo(3.4f, 14.69f)
                            lineTo(3.4f, 10.92f)
                            lineTo(3.94f, 10.39f)
                            lineTo(3.4f, 9.31f)
                            lineTo(5.01f, 6.62f)
                            lineTo(6.09f, 6.62f)
                            lineTo(6.09f, 5.55f)
                            lineTo(7.16f, 5.01f)
                            lineTo(7.7f, 3.94f)
                            lineTo(9.85f, 3.94f)
                            lineTo(10.39f, 3.4f)
                            lineTo(15.76f, 3.4f)
                            lineTo(15.76f, 2.86f)
                            lineTo(14.69f, 1.79f)
                            lineTo(11.46f, 1.79f)
                            close()
                        }
        }

        /** 火车票机票：高铁。IC-05-13 */
        val Train = wxVector("Wallet.Train") {
            vFill(fillType = PathFillType.EvenOdd) {
                            moveTo(1.25f, 10.46f)
                            lineTo(1.76f, 10.98f)
                            lineTo(1.25f, 14.05f)
                            lineTo(10.98f, 14.05f)
                            lineTo(11.49f, 13.02f)
                            lineTo(10.46f, 12.51f)
                            lineTo(8.93f, 12.51f)
                            lineTo(8.42f, 12.0f)
                            lineTo(9.44f, 9.95f)
                            lineTo(10.98f, 9.95f)
                            lineTo(12.51f, 10.98f)
                            lineTo(12.51f, 12.0f)
                            lineTo(13.02f, 12.0f)
                            lineTo(14.05f, 13.02f)
                            lineTo(15.58f, 13.02f)
                            lineTo(17.63f, 14.05f)
                            lineTo(19.17f, 14.05f)
                            lineTo(20.19f, 15.07f)
                            lineTo(20.19f, 16.1f)
                            lineTo(19.68f, 16.61f)
                            lineTo(1.76f, 16.61f)
                            lineTo(1.25f, 17.12f)
                            lineTo(1.25f, 19.17f)
                            lineTo(17.63f, 19.17f)
                            lineTo(18.14f, 19.68f)
                            lineTo(19.68f, 17.63f)
                            lineTo(20.7f, 17.63f)
                            lineTo(22.24f, 16.1f)
                            lineTo(22.24f, 15.07f)
                            lineTo(21.21f, 14.05f)
                            lineTo(21.21f, 13.54f)
                            lineTo(19.17f, 12.0f)
                            lineTo(18.14f, 12.0f)
                            lineTo(17.63f, 10.98f)
                            lineTo(16.1f, 9.95f)
                            lineTo(12.51f, 9.95f)
                            lineTo(12.0f, 9.44f)
                            lineTo(8.93f, 9.44f)
                            lineTo(8.42f, 9.95f)
                            lineTo(7.39f, 9.95f)
                            lineTo(6.88f, 9.44f)
                            lineTo(2.79f, 9.44f)
                            close()
                            moveTo(21.21f, 7.39f)
                            lineTo(21.21f, 6.37f)
                            lineTo(20.19f, 5.86f)
                            lineTo(20.19f, 4.32f)
                            lineTo(19.68f, 3.81f)
                            lineTo(18.65f, 3.81f)
                            lineTo(15.58f, 5.35f)
                            lineTo(14.05f, 5.35f)
                            lineTo(13.54f, 4.83f)
                            lineTo(13.02f, 5.35f)
                            lineTo(10.98f, 5.35f)
                            lineTo(13.02f, 7.39f)
                            lineTo(15.07f, 7.39f)
                            lineTo(15.58f, 7.9f)
                            lineTo(16.61f, 7.39f)
                            lineTo(17.63f, 8.42f)
                            lineTo(19.68f, 8.42f)
                            close()
                        }
        }

        /** 酒店民宿：床 + 月。IC-05-14 */
        val Hotel = wxVector("Wallet.Hotel") {
            vStroke(1.8f) {
                moveTo(4f, 18f); lineTo(4f, 8f)
                moveTo(4f, 13f); lineTo(20f, 13f); lineTo(20f, 18f)
                moveTo(4f, 16f); lineTo(20f, 16f)
                moveTo(7f, 13f); lineTo(7f, 11f); curveTo(7f, 10.2f, 7.6f, 9.6f, 8.4f, 9.6f)
                lineTo(11f, 9.6f); curveTo(11.8f, 9.6f, 12.4f, 10.2f, 12.4f, 11f); lineTo(12.4f, 13f)
                moveTo(17.2f, 4.6f); curveTo(15.8f, 5.2f, 15.4f, 7.2f, 16.6f, 8.4f)
                curveTo(17.4f, 9.2f, 18.8f, 9.2f, 19.6f, 8.4f)
            }
        }

        /** 购物消费-购物袋（05 稿面折叠区外，几何待设计稿校准；调用处 tint）。IC-05-18 */
        val ShoppingBag = wxVector("Wallet.ShoppingBag") {
            vStroke(1.7f) {
                moveTo(6f, 9f); lineTo(18f, 9f); lineTo(19f, 20f); lineTo(5f, 20f); close()
                moveTo(9f, 9f); curveTo(9f, 5.6f, 15f, 5.6f, 15f, 9f)
            }
        }

        /** 购物消费-优惠券（05 稿面折叠区外，几何待校准）。IC-05-19 */
        val Coupon = wxVector("Wallet.Coupon") {
            vStroke(1.7f) {
                roundRect(4f, 8f, 16f, 8f, 2f)
                moveTo(12f, 8f); lineTo(12f, 16f)
                circle(12f, 12f, 1.3f)
            }
        }

        /** 购物消费-礼品（05 稿面折叠区外，几何待校准）。IC-05-20 */
        val Gift = wxVector("Wallet.Gift") {
            vStroke(1.7f) {
                moveTo(5f, 11f); lineTo(19f, 11f); lineTo(19f, 20f); lineTo(5f, 20f); close()
                moveTo(4f, 8f); lineTo(20f, 8f); lineTo(20f, 11f); lineTo(4f, 11f); close()
                moveTo(12f, 8f); lineTo(12f, 20f)
                moveTo(12f, 8f); curveTo(10.5f, 5.5f, 7.5f, 6f, 8.5f, 8f)
                moveTo(12f, 8f); curveTo(13.5f, 5.5f, 16.5f, 6f, 15.5f, 8f)
            }
        }
    }

    /* ============================================================ Favorites 收藏 */
    object Favorites {
        /** 文件文档（06 卡片文件变体）。 */
        val File = wxVector("Favorites.File") {
            vStroke(1.7f) {
                moveTo(7f, 3f); lineTo(15f, 3f); lineTo(19f, 7f); lineTo(19f, 21f); lineTo(7f, 21f); close()
                moveTo(15f, 3f); lineTo(15f, 7f); lineTo(19f, 7f)
                moveTo(10f, 12f); lineTo(15f, 12f); moveTo(10f, 16f); lineTo(15f, 16f)
            }
        }

        /** 筛选漏斗。 */
        val Filter = wxVector("Favorites.Filter") {
            vStroke(1.7f) {
                moveTo(4f, 5f); lineTo(20f, 5f); lineTo(14f, 12f); lineTo(14f, 18f); lineTo(10f, 20f); lineTo(10f, 12f); close()
            }
        }

        /** 收藏星（ReadingPage 独立收藏星，描边 1.8 圆头）。 */
        val Star = wxVector("Favorites.Star") {
            vStroke(1.8f) {
                moveTo(12f, 2.6f)
                lineTo(14.35f, 8.76f); lineTo(21f, 9.06f); lineTo(15.8f, 13.24f)
                lineTo(17.58f, 19.69f); lineTo(12f, 16f); lineTo(6.42f, 19.69f)
                lineTo(8.2f, 13.24f); lineTo(3f, 9.06f); lineTo(9.65f, 8.76f); close()
            }
        }

        /** 收藏心（ReadingPage 独立心形，描边 1.8 圆头）。 */
        val Heart = wxVector("Favorites.Heart") {
            vStroke(1.8f) {
                moveTo(12f, 20.6f)
                curveTo(12f, 20.6f, 3.6f, 14.6f, 3.6f, 9.3f)
                curveTo(3.6f, 6.3f, 5.9f, 4.3f, 8.4f, 4.3f)
                curveTo(10.1f, 4.3f, 11.4f, 5.3f, 12f, 6.7f)
                curveTo(12.6f, 5.3f, 13.9f, 4.3f, 15.6f, 4.3f)
                curveTo(18.1f, 4.3f, 20.4f, 6.3f, 20.4f, 9.3f)
                curveTo(20.4f, 14.6f, 12f, 20.6f, 12f, 20.6f)
            }
        }
    }

    /* ============================================================ Moments 动态主页 */
    object Moments {
        /** 封面右上聊天气泡按钮。IC-07-02 */
        val ChatBubble = wxVector("Moments.ChatBubble") {
            vStroke(1.8f) {
                moveTo(4f, 5f); lineTo(20f, 5f); curveTo(20.6f, 5f, 21f, 5.4f, 21f, 6f)
                lineTo(21f, 15f); curveTo(21f, 15.6f, 20.6f, 16f, 20f, 16f)
                lineTo(9.5f, 16f); lineTo(5f, 20f); lineTo(5f, 16f); lineTo(4f, 16f)
                curveTo(3.4f, 16f, 3f, 15.6f, 3f, 15f); lineTo(3f, 6f); curveTo(3f, 5.4f, 3.4f, 5f, 4f, 5f)
                moveTo(8f, 10.5f); lineTo(8.01f, 10.5f); moveTo(12f, 10.5f); lineTo(12.01f, 10.5f); moveTo(16f, 10.5f); lineTo(16.01f, 10.5f)
            }
        }

        /** 实心白气泡（07 封面右上，无三点）。IC-07-02；原 ChatBubble 保留给 06/阅读页。 */
        val BubbleSolid = wxVector("Moments.BubbleSolid") {
            vFill {
                roundRect(3f, 4.5f, 18f, 12.5f, 3.2f)
                moveTo(7.6f, 16.8f); lineTo(5.6f, 20.2f); lineTo(10.9f, 16.8f); close()
            }
        }

        /** 发表相机。IC-07-03 */
        val Camera = wxVector("Moments.Camera") {
            vFill(fillType = PathFillType.EvenOdd) {
                moveTo(3f, 10f)
                curveTo(3f, 8.3f, 4.3f, 7f, 6f, 7f)
                lineTo(8.5f, 7f); lineTo(9.8f, 5f); lineTo(14.2f, 5f); lineTo(15.5f, 7f)
                lineTo(18f, 7f)
                curveTo(19.7f, 7f, 21f, 8.3f, 21f, 10f)
                lineTo(21f, 17f)
                curveTo(21f, 18.7f, 19.7f, 20f, 18f, 20f)
                lineTo(6f, 20f)
                curveTo(4.3f, 20f, 3f, 18.7f, 3f, 17f)
                close()
                circle(12f, 13.6f, 3.3f)
            }
        }

        /** 私密发表锁。IC-07-04 */
        val Lock = wxVector("Moments.Lock") {
            vFill(fillType = PathFillType.EvenOdd) {
                roundRect(5f, 10f, 14f, 10f, 2.2f)
                circle(12f, 14.7f, 1.5f)
                roundRect(11.3f, 15.4f, 1.4f, 2.3f, 0.6f)
            }
            vStroke(2.2f) {
                moveTo(8f, 10f); lineTo(8f, 8f)
                curveTo(8f, 5.8f, 9.8f, 4.2f, 12f, 4.2f)
                curveTo(14.2f, 4.2f, 16f, 5.8f, 16f, 8f); lineTo(16f, 10f)
            }
        }

        /** 评论气泡（ReadingPage 评论入口；语义补全）。 */
        val Comment = wxVector("Moments.Comment") {
            vStroke(1.8f) {
                roundRect(3.4f, 4.4f, 17.2f, 12.2f, 3.2f)
                moveTo(7.2f, 16.6f); lineTo(6.2f, 20.2f); lineTo(10.8f, 16.6f)
            }
            vFill {
                circle(8.4f, 10.5f, 1.15f)
                circle(12f, 10.5f, 1.15f)
                circle(15.6f, 10.5f, 1.15f)
            }
        }
    }

    /* ============================================================ Shop 小店与卡包 */
    object Shop {
        /** 订单：剪贴板。IC-08-01 */
        val Order = wxVector("Shop.Order") {
            vStroke(1.8f) {
                roundRect(5f, 4f, 14f, 17f, 2f)
                moveTo(9f, 4f); curveTo(9f, 2.9f, 10.3f, 2.4f, 12f, 2.4f); curveTo(13.7f, 2.4f, 15f, 2.9f, 15f, 4f)
                moveTo(8.5f, 11f); lineTo(15.5f, 11f); moveTo(8.5f, 15f); lineTo(14f, 15f)
            }
        }

        /** 购物车。IC-08-02 */
        val Cart = wxVector("Shop.Cart") {
            vStroke(1.8f) {
                moveTo(3f, 4f); lineTo(5.2f, 4f); lineTo(7f, 15f); lineTo(18f, 15f); lineTo(20f, 8f); lineTo(6.2f, 8f)
                circle(9.2f, 19f, 1.3f); circle(17f, 19f, 1.3f)
            }
        }

        /** 卡包：叠卡。IC-08-03 */
        val CardPack = wxVector("Shop.CardPack") {
            vStroke(color = Color(0xFF3FA866), width = 1.8f) {
                roundRect(6.8f, 3.8f, 14f, 10f, 2f)
            }
            vStroke(color = Color(0xFF3C76E6), width = 1.8f) {
                roundRect(3.2f, 6.4f, 14f, 10f, 2f)
                moveTo(3.2f, 10.8f); lineTo(17.2f, 10.8f)
            }
        }

        /** 限时秒杀：闪电。IC-08-04 */
        val FlashSale = wxVector("Shop.FlashSale") {
            vStroke(1.8f) {
                moveTo(13f, 2.5f); lineTo(5.5f, 13.2f); lineTo(11f, 13.2f)
                lineTo(10f, 21.5f); lineTo(18.5f, 10.6f); lineTo(13f, 10.6f); close()
            }
        }

        /** 满减专区：标签。IC-08-06 */
        val Discount = wxVector("Shop.Discount") {
            vStroke(1.8f) {
                roundRect(4f, 5.5f, 16f, 14.5f, 2.2f)
                moveTo(4f, 10.2f); lineTo(20f, 10.2f)
                circle(8.6f, 7.9f, 1.25f)
                moveTo(12.5f, 13.2f); lineTo(17f, 13.2f)
                moveTo(12.5f, 16f); lineTo(16f, 16f)
            }
        }

        /** 签到：日历勾。IC-08-07 */
        val SignIn = wxVector("Shop.SignIn") {
            vStroke(1.8f) {
                roundRect(4f, 5f, 16f, 15f, 2.2f)
                moveTo(4f, 9.5f); lineTo(20f, 9.5f)
                moveTo(9f, 3.5f); lineTo(9f, 6.5f); moveTo(15f, 3.5f); lineTo(15f, 6.5f)
                moveTo(8.5f, 14.5f); lineTo(11f, 17f); lineTo(15.5f, 12.5f)
            }
        }

        /** 平台保障：盾勾。IC-08-13 */
        val Shield = wxVector("Shop.Shield") {
            vStroke(1.7f) {
                moveTo(12f, 3.2f); lineTo(19f, 6f); lineTo(19f, 12f)
                curveTo(19f, 16.2f, 16.2f, 19.2f, 12f, 20.8f)
                curveTo(7.8f, 19.2f, 5f, 16.2f, 5f, 12f); lineTo(5f, 6f); close()
                moveTo(8.6f, 12f); lineTo(11f, 14.4f); lineTo(15.4f, 9.8f)
            }
        }

        /** 推荐双爱心（单色版；彩色版可由调用处 tint）。IC-08-14 */
        val Heart = wxVector("Shop.Heart") {
            vFill {
                moveTo(10.6f, 19.6f)
                curveTo(10.6f, 19.6f, 3.2f, 14.5f, 3.2f, 9.3f)
                curveTo(3.2f, 6.5f, 5.3f, 4.7f, 7.6f, 4.7f)
                curveTo(9.2f, 4.7f, 10.4f, 5.6f, 11f, 6.9f)
                curveTo(11.6f, 5.6f, 12.8f, 4.7f, 14.4f, 4.7f)
                curveTo(16.7f, 4.7f, 18.8f, 6.5f, 18.8f, 9.3f)
                curveTo(18.8f, 14.5f, 11.6f, 19.6f, 10.6f, 19.6f)
            }
            vStroke(1.8f) {
                moveTo(16.4f, 19.7f)
                curveTo(16.4f, 19.7f, 12.3f, 17.0f, 12.3f, 14.2f)
                curveTo(12.3f, 12.6f, 13.5f, 11.6f, 14.8f, 11.6f)
                curveTo(15.6f, 11.6f, 16.2f, 12.1f, 16.4f, 12.8f)
                curveTo(16.6f, 12.1f, 17.2f, 11.6f, 18.0f, 11.6f)
                curveTo(19.3f, 11.6f, 20.5f, 12.6f, 20.5f, 14.2f)
                curveTo(20.5f, 17.0f, 16.4f, 19.7f, 16.4f, 19.7f)
            }
        }

        /** 平台提示条票券。IC-08-16 */
        val BannerTicket = wxVector("Shop.BannerTicket") {
            vStroke(1.8f) {
                moveTo(4f, 8f); curveTo(4f, 6.9f, 4.9f, 6f, 6f, 6f); lineTo(18f, 6f)
                curveTo(19.1f, 6f, 20f, 6.9f, 20f, 8f); lineTo(20f, 10f)
                curveTo(18.8f, 10f, 18.8f, 12f, 20f, 12f); lineTo(20f, 16f)
                curveTo(20f, 17.1f, 19.1f, 18f, 18f, 18f); lineTo(6f, 18f)
                curveTo(4.9f, 18f, 4f, 17.1f, 4f, 16f); lineTo(4f, 14f)
                curveTo(5.2f, 14f, 5.2f, 12f, 4f, 12f); close()
                moveTo(13f, 6.5f); lineTo(13f, 17.5f)
            }
        }
    }

    /* ============================================================ Stickers 精选表情 */
    object Stickers {
        /** 添加（圆角方块 + 加号）。 */
        val Add = wxVector("Stickers.Add") {
            vStroke(1.8f) {
                roundRect(4f, 4f, 16f, 16f, 4f)
                moveTo(12f, 9f); lineTo(12f, 15f); moveTo(9f, 12f); lineTo(15f, 12f)
            }
        }

        /** 轮播占位图片。 */
        val Carousel = wxVector("Stickers.Carousel") {
            vStroke(1.7f) {
                roundRect(3f, 5f, 18f, 14f, 2f)
                circle(8.5f, 9.5f, 1.4f)
                moveTo(5f, 17f); lineTo(10f, 12f); lineTo(13f, 15f); lineTo(15f, 13f); lineTo(19f, 17f)
            }
        }
    }

    /* ============================================================ Settings 设置 */
    object Settings {
        /** 返回（复用 Nav.Back）。IC-11-01 */
        val Back: ImageVector = Nav.Back
        /** 搜索（复用 Nav.Search）。IC-11-02 */
        val Search: ImageVector = Nav.Search
        /** 右箭头（复用 Common.ChevronRight）。IC-11-03 */
        val Chevron: ImageVector = Common.ChevronRight
    }

    /* ============================================================ Common 通用 */
    object Common {
        /** 右箭头 chevron（16dp / 1.6dp）。IC-03-11 / IC-04-11 / IC-11-03 */
        val ChevronRight = wxVector("Common.ChevronRight") {
            vStroke(1.6f) { moveTo(9f, 5f); lineTo(16f, 12f); lineTo(9f, 19f) }
        }

        /** 左箭头（= Nav.Back）。 */
        val ChevronLeft: ImageVector = Nav.Back

        /** 下拉箭头。 */
        val ChevronDown = wxVector("Common.ChevronDown") {
            vStroke(1.6f) { moveTo(5f, 9f); lineTo(12f, 16f); lineTo(19f, 9f) }
        }

        /** 勾选（2.2dp 圆头勾）。IC-05-15 */
        val Check = wxVector("Common.Check") {
            vStroke(2.2f) { moveTo(5f, 12.6f); lineTo(10f, 17.4f); lineTo(19f, 7f) }
        }

        /** 实心小圆点（红点/状态点）。 */
        val Dot = wxVector("Common.Dot") {
            vFill { circle(12f, 12f, 4f) }
        }

        /** 定位针（LocationPage；语义补全）。 */
        val Location = wxVector("Common.Location") {
            vStroke(1.8f) {
                moveTo(12f, 21f)
                curveTo(12f, 21f, 5.6f, 14.7f, 5.6f, 9.7f)
                curveTo(5.6f, 6.1f, 8.4f, 3.3f, 12f, 3.3f)
                curveTo(15.6f, 3.3f, 18.4f, 6.1f, 18.4f, 9.7f)
                curveTo(18.4f, 14.7f, 12f, 21f, 12f, 21f)
                circle(12f, 9.7f, 2.3f)
            }
        }

        /** 最近搜索时钟（搜索页；D9 统一提升到公共入口 WxIcons，与 WxIconsV4.Common.HistoryClock 同形）。 */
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

    /** 语音消息 / 录音弹层专用图标（D9：新代码只允许引用公共入口 WxIcons，不再引 Material 图标）。 */
    object Voice {
        /** 麦克风（录音按住钮；与 WxIconsV4.Chat.Mic 同形，提升到公共入口）。 */
        val Mic = wxVector("Voice.Mic") {
            vFill { roundRect(10.2f, 3.4f, 3.6f, 8.6f, 1.8f) }
            vStroke(1.6f) {
                moveTo(7.6f, 11.4f)
                curveTo(7.6f, 15.4f, 9.9f, 17.4f, 12f, 17.4f)
                curveTo(14.1f, 17.4f, 16.4f, 15.4f, 16.4f, 11.4f)
                moveTo(12f, 17.4f); lineTo(12f, 20.4f)
                moveTo(9.4f, 20.4f); lineTo(14.6f, 20.4f)
            }
        }

        /** 播放（语音气泡播放钮，实心三角）。 */
        val Play = wxVector("Voice.Play") {
            vFill { moveTo(8.5f, 5.2f); lineTo(19f, 12f); lineTo(8.5f, 18.8f); close() }
        }

        /** 暂停（语音气泡暂停钮，双竖条）。 */
        val Pause = wxVector("Voice.Pause") {
            vFill {
                roundRect(7.2f, 5.2f, 3.4f, 13.6f, 1.2f)
                roundRect(13.4f, 5.2f, 3.4f, 13.6f, 1.2f)
            }
        }
    }

    /* ============================================================ DiscoverMore 发现线二级页补图（细线描边，D9 统一挂 WxIcons 公共入口） */
    object DiscoverMore {
        /** 点赞（拇指描边）。 */
        val ThumbUp = wxVector("DiscoverMore.ThumbUp") {
            vStroke(1.7f) {
                moveTo(7f, 10.5f); lineTo(10.5f, 10.5f); lineTo(12.6f, 5.6f)
                curveTo(13.1f, 4.5f, 14.6f, 4.9f, 14.6f, 6.1f); lineTo(14.6f, 10.5f)
                lineTo(19f, 10.5f); curveTo(20.2f, 10.5f, 20.9f, 11.5f, 20.6f, 12.6f)
                lineTo(19.4f, 17.6f); curveTo(19.2f, 18.5f, 18.4f, 19.1f, 17.5f, 19.1f)
                lineTo(7f, 19.1f); close()
                moveTo(7f, 10.5f); lineTo(7f, 19.1f)
            }
        }

        /** 分享（三点连线）。 */
        val Share = wxVector("DiscoverMore.Share") {
            vStroke(1.7f) {
                circle(18f, 5f, 2.4f)
                circle(6f, 12f, 2.4f)
                circle(18f, 19f, 2.4f)
                moveTo(8.2f, 10.8f); lineTo(15.8f, 6.2f)
                moveTo(8.2f, 13.2f); lineTo(15.8f, 17.8f)
            }
        }

        /** 换一批/刷新（环形箭头）。 */
        val Refresh = wxVector("DiscoverMore.Refresh") {
            vStroke(1.8f) {
                moveTo(19.5f, 12f); curveTo(19.5f, 7.9f, 16.2f, 4.6f, 12.1f, 4.6f)
                curveTo(9.4f, 4.6f, 7f, 6.1f, 5.8f, 8.4f)
                moveTo(4.5f, 5.4f); lineTo(5.8f, 8.6f); lineTo(9f, 7.4f)
                moveTo(4.5f, 12f); curveTo(4.5f, 16.1f, 7.8f, 19.4f, 11.9f, 19.4f)
                curveTo(14.6f, 19.4f, 17f, 17.9f, 18.2f, 15.6f)
                moveTo(19.5f, 18.6f); lineTo(18.2f, 15.4f); lineTo(15f, 16.6f)
            }
        }

        /** 问一问（圆圈问号）。 */
        val Help = wxVector("DiscoverMore.Help") {
            vStroke(1.7f) {
                circle(12f, 12f, 9f)
                moveTo(9.4f, 9.4f); curveTo(9.4f, 7.9f, 10.6f, 7f, 12f, 7f)
                curveTo(13.5f, 7f, 14.6f, 8f, 14.6f, 9.3f)
                curveTo(14.6f, 10.6f, 13.4f, 11.1f, 12.4f, 11.8f)
                curveTo(11.7f, 12.3f, 11.6f, 12.9f, 11.6f, 13.6f)
                moveTo(12f, 16.6f); lineTo(12f, 16.7f)
            }
        }

        /** 翻转镜头（相机 + 环形箭头）。 */
        val FlipCamera = wxVector("DiscoverMore.FlipCamera") {
            vStroke(1.7f) {
                roundRect(3f, 7f, 13f, 11f, 2.2f)
                moveTo(8f, 7f); lineTo(9.2f, 5.2f); lineTo(12.4f, 5.2f); lineTo(13.6f, 7f)
                circle(9.5f, 12.5f, 2.6f)
                moveTo(17.5f, 9.5f); curveTo(19.2f, 10.6f, 20f, 12.4f, 19.6f, 14.2f)
                moveTo(19.6f, 14.2f); lineTo(19.4f, 11.8f); lineTo(17.2f, 12.6f)
            }
        }

        /** 音符（听一听迷你播放器）。 */
        val MusicNote = wxVector("DiscoverMore.MusicNote") {
            vStroke(1.7f) {
                moveTo(9f, 18f); lineTo(9f, 6.5f); lineTo(19f, 4.5f); lineTo(19f, 16f)
            }
            vFill { circle(7.2f, 18f, 2.4f); circle(17.2f, 16f, 2.4f) }
        }

        /** 小窗（视频号顶部小窗）。 */
        val Pip = wxVector("DiscoverMore.Pip") {
            vStroke(1.7f) {
                roundRect(3f, 5f, 18f, 14f, 2.2f)
                roundRect(12f, 11f, 6.5f, 5.5f, 1.2f)
            }
        }

        /** 四宫格（更多圈子）。 */
        val Grid = wxVector("DiscoverMore.Grid") {
            vStroke(1.7f) {
                roundRect(4f, 4f, 6.5f, 6.5f, 1.4f)
                roundRect(13.5f, 4f, 6.5f, 6.5f, 1.4f)
                roundRect(4f, 13.5f, 6.5f, 6.5f, 1.4f)
                roundRect(13.5f, 13.5f, 6.5f, 6.5f, 1.4f)
            }
        }

        /** 视频（直播/视频骨架备用）。 */
        val Video = wxVector("DiscoverMore.Video") {
            vStroke(1.7f) {
                roundRect(3f, 6f, 18f, 12f, 2.2f)
                moveTo(10f, 9.8f); lineTo(15f, 12f); lineTo(10f, 14.2f); close()
            }
        }
    }

    /* ============================================================ 单聊通话（feature/call，Phase 1） */
    object Call {
        /** 麦克风关闭（麦克风 + 斜杠）。 */
        val MicOff = wxVector("Call.MicOff") {
            vStroke(1.7f) {
                roundRect(9f, 3f, 6f, 11f, 3f)
                moveTo(6f, 11f); curveTo(6f, 15f, 8.6f, 17f, 12f, 17f)
                curveTo(15.4f, 17f, 18f, 15f, 18f, 11f)
                moveTo(12f, 17f); lineTo(12f, 21f)
                moveTo(9f, 21f); lineTo(15f, 21f)
                moveTo(4f, 4f); lineTo(20f, 20f)
            }
        }

        /** 扬声器开启。 */
        val Speaker = wxVector("Call.Speaker") {
            vStroke(1.7f) {
                moveTo(4f, 9f); lineTo(8f, 9f); lineTo(13f, 5f); lineTo(13f, 19f)
                lineTo(8f, 15f); lineTo(4f, 15f); close()
                moveTo(16f, 9f); curveTo(17.6f, 10.6f, 17.6f, 13.4f, 16f, 15f)
                moveTo(18.4f, 6.8f); curveTo(21f, 9.4f, 21f, 14.6f, 18.4f, 17.2f)
            }
        }

        /** 扬声器关闭。 */
        val SpeakerOff = wxVector("Call.SpeakerOff") {
            vStroke(1.7f) {
                moveTo(4f, 9f); lineTo(8f, 9f); lineTo(13f, 5f); lineTo(13f, 19f)
                lineTo(8f, 15f); lineTo(4f, 15f); close()
                moveTo(16.5f, 9.5f); lineTo(21f, 14.5f)
                moveTo(21f, 9.5f); lineTo(16.5f, 14.5f)
            }
        }

        /** 摄像头关闭（摄像机 + 斜杠）。 */
        val VideoOff = wxVector("Call.VideoOff") {
            vStroke(1.7f) {
                roundRect(3f, 7f, 12f, 10f, 2f)
                moveTo(15f, 10f); lineTo(21f, 7f); lineTo(21f, 17f); lineTo(15f, 14f); close()
                moveTo(3.5f, 3.5f); lineTo(20.5f, 20.5f)
            }
        }

        /** 挂断（红色圆底内的白色听筒，UI 层负责红圆背景）。 */
        val Hangup = wxVector("Call.Hangup") {
            vStroke(1.9f) {
                moveTo(5f, 10f); curveTo(6f, 6.2f, 18f, 6.2f, 19f, 10f)
                roundRect(3.2f, 9.4f, 3.6f, 3.4f, 1.3f)
                roundRect(17.2f, 9.4f, 3.6f, 3.4f, 1.3f)
            }
        }

        /** 加人（人形 + 加号）。 */
        val AddPerson = wxVector("Call.AddPerson") {
            vStroke(1.7f) {
                circle(9.5f, 8f, 3f)
                moveTo(3.5f, 20f); curveTo(3.8f, 16.4f, 6.2f, 14.6f, 9.5f, 14.6f)
                curveTo(12.4f, 14.6f, 14.6f, 16.1f, 15.6f, 18.4f)
                moveTo(18.2f, 13.6f); lineTo(18.2f, 18.4f)
                moveTo(15.8f, 16f); lineTo(20.6f, 16f)
            }
        }

        /** 解锁（锁定布局切换回通话中）。 */
        val Unlock = wxVector("Call.Unlock") {
            vStroke(1.7f) {
                roundRect(5f, 10.5f, 14f, 10f, 2f)
                moveTo(8f, 10.5f); lineTo(8f, 7.6f)
                curveTo(8f, 4.8f, 10.1f, 3.2f, 12.3f, 3.2f)
                curveTo(14.1f, 3.2f, 15.5f, 4.3f, 16.1f, 5.9f)
            }
        }

        /** 切语音（听筒）。 */
        val SwitchVoice = wxVector("Call.SwitchVoice") {
            vStroke(1.7f) {
                moveTo(5.2f, 4.6f); lineTo(8.1f, 4.2f); lineTo(9.6f, 7.6f); lineTo(7.6f, 9.2f)
                curveTo(8.7f, 11.4f, 10.6f, 13.3f, 12.8f, 14.4f)
                lineTo(14.4f, 12.4f); lineTo(17.8f, 13.9f); lineTo(17.4f, 16.8f)
                curveTo(17.2f, 17.9f, 16.1f, 18.5f, 15.1f, 18.2f)
                curveTo(9.9f, 17.1f, 6.1f, 13.1f, 5.1f, 7.9f)
                curveTo(4.9f, 6.7f, 4.9f, 5.5f, 5.2f, 4.6f); close()
            }
        }

        /** 模糊背景（水滴/虚化）。 */
        val Blur = wxVector("Call.Blur") {
            vStroke(1.7f) {
                moveTo(12f, 4f); curveTo(12f, 4f, 7f, 10.2f, 7f, 14.2f)
                curveTo(7f, 17.1f, 9.2f, 19f, 12f, 19f)
                curveTo(14.8f, 19f, 17f, 17.1f, 17f, 14.2f)
                curveTo(17f, 10.2f, 12f, 4f, 12f, 4f); close()
            }
        }
    }

    /* ============================================================ 媒体选择 / 拍摄（feature/media，Phase 1） */
    object Media {
        /** 单张图片。 */
        val Image = wxVector("Media.Image") {
            vStroke(1.7f) {
                roundRect(3f, 4f, 18f, 16f, 2f)
                circle(8.6f, 9.2f, 1.5f)
                moveTo(4f, 17f); lineTo(9.2f, 12.2f); lineTo(13f, 15.6f); lineTo(15f, 14f); lineTo(20f, 18.2f)
            }
        }

        /** 多张图片（重叠双框）。 */
        val Images = wxVector("Media.Images") {
            vStroke(1.7f) {
                roundRect(7.5f, 3.5f, 13.5f, 13.5f, 2f)
                roundRect(3f, 7f, 13.5f, 13.5f, 2f)
            }
        }

        /** 原图（图片 + 对勾）。 */
        val Original = wxVector("Media.Original") {
            vStroke(1.7f) {
                roundRect(3f, 5f, 18f, 14f, 2f)
                moveTo(7.2f, 12.2f); lineTo(10.6f, 15.4f); lineTo(16.8f, 8.6f)
            }
        }

        /** 发送（纸飞机）。 */
        val Send = wxVector("Media.Send") {
            vStroke(1.7f) {
                moveTo(3f, 11f); lineTo(21f, 3f); lineTo(14f, 21f); lineTo(11f, 13f); close()
                moveTo(11f, 13f); lineTo(21f, 3f)
            }
        }

        /** 选中圆圈（圆圈 + 对勾）。 */
        val CheckCircle = wxVector("Media.CheckCircle") {
            vStroke(1.7f) {
                circle(12f, 12f, 9f)
                moveTo(8f, 12.3f); lineTo(10.8f, 15.1f); lineTo(16.2f, 9.4f)
            }
        }

        /** 快门（外环 + 实心内圆）。 */
        val Shutter = wxVector("Media.Shutter") {
            vStroke(1.8f) { circle(12f, 12f, 8f) }
            vFill { circle(12f, 12f, 4.2f) }
        }

        /** 链接（收藏 tab：链接）。 */
        val Link = wxVector("Media.Link") {
            vStroke(1.7f) {
                moveTo(9.2f, 14.8f); lineTo(14.8f, 9.2f)
                moveTo(8.6f, 15.4f); curveTo(6.8f, 17.2f, 4.2f, 16.8f, 3.8f, 14.7f)
                curveTo(3.4f, 12.7f, 4.9f, 10.8f, 6.9f, 10.4f); lineTo(9.4f, 7.9f)
                moveTo(15.4f, 8.6f); curveTo(17.2f, 6.8f, 19.8f, 7.2f, 20.2f, 9.3f)
                curveTo(20.6f, 11.3f, 19.1f, 13.2f, 17.1f, 13.6f); lineTo(14.6f, 16.1f)
            }
        }
    }
}

/* ------------------------------------------------------------------ 矢量构建辅助 */

private fun wxVector(name: String, block: ImageVector.Builder.() -> Unit): ImageVector =
    ImageVector.Builder(
        name = "WxIcons.$name",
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
