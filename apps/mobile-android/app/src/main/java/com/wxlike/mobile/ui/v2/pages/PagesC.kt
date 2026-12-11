package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxCard
import com.wxlike.mobile.ui.v2.components.WxCell
import com.wxlike.mobile.ui.v2.components.WxDarkScreen
import com.wxlike.mobile.ui.v2.components.WxDivider
import com.wxlike.mobile.ui.v2.components.WxEmpty
import com.wxlike.mobile.ui.v2.components.WxIconBtn
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxLineIcon
import com.wxlike.mobile.ui.v2.components.WxPhoto
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSearchInput
import com.wxlike.mobile.ui.v2.components.WxSectionLabel
import com.wxlike.mobile.ui.v2.components.WxTopBar
import com.wxlike.mobile.ui.v2.components.WxAvatar
import com.wxlike.mobile.ui.v2.data.WxArticle
import com.wxlike.mobile.ui.v2.data.WxMiniApp
import com.wxlike.mobile.ui.v2.data.wxArticles
import com.wxlike.mobile.ui.v2.data.wxChats
import com.wxlike.mobile.ui.v2.data.wxMessages
import com.wxlike.mobile.ui.v2.data.wxMiniApps
import com.wxlike.mobile.ui.v2.data.wxPeople

// C 组：小程序 / 搜索 / 扫一扫 / 文章 / 位置共享（v3 重排）。
// 统一语言：44dp 顶栏（返回 WxIcons.Nav.Back）、WxColor.page 底、白卡 8dp 圆角 / 8dp 外距、
// 49dp 列表行、1px WxColor.hair(#F0F0F0) 分割线、仅用 WxType.*；图标全部走 WxIcons/WxBrandIcons。
// 后台缺失（mini.* / msg.search / scan.* / article.* / discovery.location.*）只给 toast，不伪造结果。

/* ================================================================ 1. 小程序 */

@Composable
fun MiniPage(nav: WxNav) {
    val toast = LocalWxToast.current
    WxScreen {
        WxTopBar("小程序", onBack = { nav.pop() })

        LazyColumn(Modifier.weight(1f).fillMaxWidth()) {
            if (wxMiniApps.isEmpty()) {
                item {
                    Box(
                        Modifier.fillMaxWidth().height(320.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text("暂无小程序", style = WxType.bigTitle)
                    }
                }
            } else {
                item { WxSectionLabel("最近使用") }
                item {
                    WxCard {
                        MiniAppRows(wxMiniApps.take(4)) { app ->
                            toast("演示数据：小程序「${app.name}」未接入（EE-2）")
                        }
                    }
                }
                item { Spacer(Modifier.height(10.dp)) }
                item { WxSectionLabel("发现 · 分类推荐") }
                item {
                    WxCard {
                        MiniAppRows(wxMiniApps.drop(4)) { app ->
                            toast("演示数据：小程序「${app.name}」未接入（EE-2）")
                        }
                    }
                }
                item { Spacer(Modifier.height(12.dp)) }
            }
        }
    }
}

@Composable
private fun MiniAppRows(apps: List<WxMiniApp>, onClick: (WxMiniApp) -> Unit) {
    Column(Modifier.fillMaxWidth()) {
        apps.forEachIndexed { index, app ->
            WxCell(
                label = app.name,
                sublabel = app.desc,
                icon = { MiniAppIcon() },
                showChevron = true,
                border = index != apps.lastIndex,
                onClick = { onClick(app) },
            )
        }
    }
}

@Composable
private fun MiniAppIcon() {
    Box(
        Modifier
            .size(40.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(WxColor.pageTint),
        contentAlignment = Alignment.Center,
    ) {
        WxLineIcon(WxIcons.Discover.MiniProgram, tint = WxColor.ink2, size = 20.dp)
    }
}

/* ================================================================ 2. 搜索 */

private val searchCategories: List<String> =
    listOf("综合", "聊天记录", "联系人", "文章", "订阅号", "小程序")

private data class ChatMatch(val convId: String, val convName: String, val snippet: String)

@Composable
fun SearchPage(nav: WxNav) {
    val toast = LocalWxToast.current
    var query by remember { mutableStateOf("") }
    var category by remember { mutableStateOf(0) }

    val chatMatches = remember(query) {
        if (query.isBlank()) {
            emptyList()
        } else {
            wxMessages.entries.flatMap { (convId, msgs) ->
                val convName = wxChats.firstOrNull { it.id == convId }?.name ?: convId
                msgs.filter { m ->
                    convName.contains(query, ignoreCase = true) ||
                        m.text.contains(query, ignoreCase = true)
                }.map { m -> ChatMatch(convId, convName, m.text) }
            }.distinctBy { it.convId to it.snippet }
        }
    }
    val peopleMatches = remember(query) {
        if (query.isBlank()) {
            emptyList()
        } else {
            wxPeople.filter { p ->
                p.name.contains(query, ignoreCase = true) ||
                    p.note.contains(query, ignoreCase = true) ||
                    p.region.contains(query, ignoreCase = true)
            }
        }
    }
    val articleMatches = remember(query) {
        if (query.isBlank()) {
            emptyList()
        } else {
            wxArticles.filter { a ->
                a.title.contains(query, ignoreCase = true) ||
                    a.summary.contains(query, ignoreCase = true) ||
                    a.author.contains(query, ignoreCase = true)
            }
        }
    }

    WxScreen {
        // 44dp 顶栏：返回 + 34dp 可输入搜索框（WxSearchInput 内部为 WxTextField）+ 取消。
        Row(
            Modifier
                .fillMaxWidth()
                .height(44.dp)
                .background(WxColor.page)
                .padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WxIconBtn(
                WxIcons.Nav.Back,
                "返回",
                tint = WxColor.ink,
                size = 24.dp,
                onClick = { nav.pop() },
            )
            WxSearchInput(
                value = query,
                onValueChange = { query = it },
                hint = "搜索",
                modifier = Modifier.weight(1f),
            )
            Text(
                "取消",
                style = WxType.rowTitle.copy(fontSize = 15.sp),
                modifier = Modifier
                    .padding(start = 8.dp)
                    .clickable { nav.pop() },
            )
        }

        LazyColumn(Modifier.weight(1f).fillMaxWidth()) {
            item { SearchCategoryRow(category) { category = it } }

            if (query.isBlank()) {
                item { WxSectionLabel("搜索指定内容") }
                item {
                    WxCard {
                        SpecifyContentRows { label ->
                            toast("演示数据：搜索指定内容「$label」未接入（CE-2）")
                        }
                    }
                }
                item { Spacer(Modifier.height(12.dp)) }
            } else if (chatMatches.isEmpty() && peopleMatches.isEmpty() && articleMatches.isEmpty()) {
                item { WxEmpty("没有找到相关内容") }
            } else {
                if (chatMatches.isNotEmpty()) {
                    item { WxSectionLabel("聊天记录") }
                    items(chatMatches, key = { it.convId + it.snippet }) { match ->
                        WxCell(
                            label = match.convName,
                            sublabel = match.snippet,
                            icon = { SearchIconBlock(WxIcons.Moments.ChatBubble) },
                            onClick = { nav.push(WxPage.CHAT, match.convId) },
                        )
                    }
                }
                if (peopleMatches.isNotEmpty()) {
                    item { WxSectionLabel("联系人") }
                    items(peopleMatches, key = { it.id }) { person ->
                        WxCell(
                            label = person.name,
                            sublabel = listOf(person.note, person.region).filter { it.isNotBlank() }.joinToString(" · "),
                            icon = { WxAvatar(person.name, size = 40.dp) },
                            onClick = { nav.push(WxPage.PROFILE, person.id) },
                        )
                    }
                }
                if (articleMatches.isNotEmpty()) {
                    item { WxSectionLabel("文章") }
                    items(articleMatches, key = { it.id }) { article ->
                        WxCell(
                            label = article.title,
                            sublabel = article.summary,
                            titleStyle = WxType.rowTitleSm.copy(fontSize = 13.sp),
                            icon = { WxPhoto(article.seed, Modifier.size(46.dp), corner = 6.dp) },
                            onClick = { nav.push(WxPage.READING, article.id) },
                        )
                    }
                }
                item { Spacer(Modifier.height(12.dp)) }
            }
        }
    }
}

@Composable
private fun SearchCategoryRow(selected: Int, onSelect: (Int) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState())
            .padding(horizontal = 8.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        searchCategories.forEachIndexed { index, label ->
            val active = index == selected
            Box(
                Modifier
                    .clip(RoundedCornerShape(14.dp))
                    .then(
                        if (active) {
                            Modifier.border(1.dp, WxColor.hair, RoundedCornerShape(14.dp))
                        } else {
                            Modifier
                        },
                    )
                    .background(if (active) WxColor.card else WxColor.field)
                    .clickable { onSelect(index) }
                    .padding(horizontal = 12.dp, vertical = 6.dp),
            ) {
                Text(
                    label,
                    style = WxType.section.copy(
                        color = if (active) WxColor.ink else WxColor.ink2,
                        fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal,
                    ),
                )
            }
        }
    }
}

private val specifyItems: List<Pair<String, ImageVector>> = listOf(
    "动态" to WxIcons.Discover.Moments,
    "文章" to WxIcons.Favorites.File,
    "订阅号" to WxIcons.Contacts.Subscription,
    "小程序" to WxIcons.Discover.MiniProgram,
    "聊天记录" to WxIcons.Moments.ChatBubble,
    "联系人" to WxIcons.Contacts.NewFriend,
)

@Composable
private fun SpecifyContentRows(onPick: (String) -> Unit) {
    Column(Modifier.fillMaxWidth()) {
        specifyItems.forEachIndexed { index, (label, icon) ->
            WxCell(
                label = label,
                icon = { SearchIconBlock(icon) },
                showChevron = true,
                border = index != specifyItems.lastIndex,
                onClick = { onPick(label) },
            )
        }
    }
}

@Composable
private fun SearchIconBlock(icon: ImageVector) {
    Box(
        Modifier
            .size(40.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(WxColor.pageTint),
        contentAlignment = Alignment.Center,
    ) {
        WxLineIcon(icon, tint = WxColor.ink2, size = 20.dp)
    }
}

/* ================================================================ 3. 扫一扫 */

@Composable
fun ScanPage(nav: WxNav) {
    val toast = LocalWxToast.current
    var torch by remember { mutableStateOf(false) }

    WxDarkScreen {
        Row(
            Modifier
                .fillMaxWidth()
                .height(44.dp)
                .padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WxIconBtn(
                WxIcons.Nav.Back,
                "返回",
                tint = WxColor.white,
                size = 24.dp,
                onClick = { nav.pop() },
            )
        }

        Column(
            Modifier.weight(1f).fillMaxWidth(),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            ScanFrame()
            Text(
                "将二维码放入框内，即可自动扫描",
                style = WxType.caption.copy(color = WxColor.white.copy(alpha = 0.6f)),
                modifier = Modifier.padding(top = 22.dp),
            )
        }

        Row(
            Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(bottom = 12.dp),
            horizontalArrangement = Arrangement.SpaceEvenly,
        ) {
            ScanAction(
                icon = WxIcons.Nav.Album,
                label = "相册",
                active = false,
                onClick = { toast("演示数据：相册扫码未接入（scan.* 未进 FFI 导出 EE-3）") },
            )
            ScanAction(
                icon = WxIcons.Nav.Flashlight,
                label = "手电筒",
                active = torch,
                onClick = {
                    torch = !torch
                    toast(if (torch) "手电筒已开启（本地演示）" else "手电筒已关闭（本地演示）")
                },
            )
        }
    }
}

@Composable
private fun ScanFrame() {
    Box(Modifier.size(260.dp)) {
        Canvas(Modifier.fillMaxSize()) {
            val len = 30.dp.toPx()
            val stroke = 3.dp.toPx()
            val color = WxColor.white
            // 左上
            drawLine(color, Offset(0f, 0f), Offset(len, 0f), stroke, StrokeCap.Round)
            drawLine(color, Offset(0f, 0f), Offset(0f, len), stroke, StrokeCap.Round)
            // 右上
            drawLine(color, Offset(size.width, 0f), Offset(size.width - len, 0f), stroke, StrokeCap.Round)
            drawLine(color, Offset(size.width, 0f), Offset(size.width, len), stroke, StrokeCap.Round)
            // 左下
            drawLine(color, Offset(0f, size.height), Offset(len, size.height), stroke, StrokeCap.Round)
            drawLine(color, Offset(0f, size.height), Offset(0f, size.height - len), stroke, StrokeCap.Round)
            // 右下
            drawLine(color, Offset(size.width, size.height), Offset(size.width - len, size.height), stroke, StrokeCap.Round)
            drawLine(color, Offset(size.width, size.height), Offset(size.width, size.height - len), stroke, StrokeCap.Round)
        }
    }
}

@Composable
private fun ScanAction(icon: ImageVector, label: String, active: Boolean, onClick: () -> Unit) {
    Column(
        modifier = Modifier
            .heightIn(min = 44.dp)
            .clickable(onClick = onClick)
            .padding(vertical = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        WxLineIcon(icon, tint = if (active) WxColor.green else WxColor.white, size = 24.dp)
        Spacer(Modifier.height(4.dp))
        Text(label, style = WxType.caption.copy(color = WxColor.white))
    }
}

/* ================================================================ 4. 文章阅读 */

private val readingBodyDemo: List<String> = listOf(
    "清晨六点半，天光刚刚漫过山的轮廓。湖面还没有醒，风从很远的地方来，带来一点水汽，和青草被露水打湿的味道。",
    "我喜欢在这样的时刻出门。没有目的，也不需要赶路，只是走着，看光线一点点改变周围事物的样子。",
    "朋友说，旅行的意义是抵达。但我觉得，很多时候它只是让我们在陌生的地方，重新看见习以为常的生活。",
    "比如一顿慢慢吃完的早餐，比如路边一只晒太阳的猫，比如一整天都不用回复消息的自在。",
)

@Composable
fun ReadingPage(nav: WxNav, id: String?) {
    val toast = LocalWxToast.current
    val article = wxArticles.firstOrNull { it.id == id } ?: wxArticles.first()
    var liked by remember { mutableStateOf(false) }

    WxScreen(bg = WxColor.card) {
        WxTopBar("文章", onBack = { nav.pop() }, bg = WxColor.card)

        LazyColumn(Modifier.weight(1f).fillMaxWidth()) {
            item { ReadingBody(article) }
        }

        ReadingActionBar(
            liked = liked,
            onBack = { nav.pop() },
            onComment = { toast("演示数据：评论未接入（article.* 未进 FFI 导出 EE-2）") },
            onLike = {
                liked = !liked
                if (liked) toast("已收藏（本地演示）")
            },
        )
    }
}

@Composable
private fun ReadingBody(article: WxArticle) {
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp)) {
        Text(
            article.title,
            style = WxType.bigTitle.copy(lineHeight = 30.sp),
            maxLines = 3,
        )
        Text(
            "${article.author} · ${article.whenText} · 阅读 ${article.views}",
            style = WxType.caption,
            modifier = Modifier.padding(top = 12.dp),
        )
        Spacer(Modifier.height(14.dp))
        readingBodyDemo.forEachIndexed { index, paragraph ->
            Text(
                paragraph,
                style = WxType.body.copy(fontSize = 16.sp, lineHeight = 28.sp, color = WxColor.ink),
            )
            Spacer(Modifier.height(12.dp))
            if (index == 1) {
                WxPhoto(
                    article.seed,
                    Modifier
                        .fillMaxWidth()
                        .aspectRatio(16f / 9f),
                    corner = 8.dp,
                )
                Spacer(Modifier.height(12.dp))
            }
        }
        Spacer(Modifier.height(16.dp))
    }
}

@Composable
private fun ReadingActionBar(
    liked: Boolean,
    onBack: () -> Unit,
    onComment: () -> Unit,
    onLike: () -> Unit,
) {
    Column(
        Modifier
            .fillMaxWidth()
            .background(WxColor.card)
            .navigationBarsPadding(),
    ) {
        WxDivider()
        Row(
            Modifier
                .fillMaxWidth()
                .height(44.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceEvenly,
        ) {
            WxIconBtn(WxIcons.Nav.Back, "返回", tint = WxColor.ink2, size = 22.dp, onClick = onBack)
            WxIconBtn(WxIcons.Moments.Comment, "评论", tint = WxColor.ink2, size = 22.dp, onClick = onComment)
            WxIconBtn(
                WxIcons.Favorites.Star,
                "收藏",
                tint = if (liked) WxColor.orange else WxColor.ink2,
                size = 22.dp,
                onClick = onLike,
            )
        }
    }
}

/* ================================================================ 5. 位置共享 */

@Composable
fun LocationPage(nav: WxNav) {
    val toast = LocalWxToast.current
    val locationName = wxPeople.firstOrNull()?.name ?: "位置共享"

    WxScreen {
        WxTopBar("位置共享", onBack = { nav.pop() })

        LazyColumn(Modifier.weight(1f).fillMaxWidth()) {
            item { LocationMapBlock() }
            item { Spacer(Modifier.height(8.dp)) }
            item {
                WxCard {
                    LocationInfoCard(name = locationName)
                }
            }
            item { Spacer(Modifier.height(8.dp)) }
            item {
                WxCard {
                    StopShareButton {
                        toast("演示数据：位置共享未接入（discovery.location.* SE-1）")
                    }
                }
            }
            item { Spacer(Modifier.height(12.dp)) }
        }
    }
}

@Composable
private fun LocationMapBlock() {
    Box(
        Modifier
            .fillMaxWidth()
            .height(300.dp)
            .background(WxColor.placeholder),
    )
}

@Composable
private fun LocationInfoCard(name: String) {
    WxCell(
        label = name,
        sublabel = "十堰市茅箭区 · 演示位置（SE-1 未接入）",
        icon = { LocationPinBlock() },
        showChevron = false,
        border = false,
        onClick = null,
    )
}

@Composable
private fun LocationPinBlock() {
    Box(
        Modifier
            .size(40.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(WxColor.pageTint),
        contentAlignment = Alignment.Center,
    ) {
        WxLineIcon(WxIcons.Common.Location, tint = WxColor.ink2, size = 24.dp)
    }
}

@Composable
private fun StopShareButton(onClick: () -> Unit) {
    Box(
        Modifier
            .fillMaxWidth()
            .padding(12.dp)
            .height(44.dp)
            .clip(RoundedCornerShape(8.dp))
            .border(1.dp, WxColor.red, RoundedCornerShape(8.dp))
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text("停止共享", style = WxType.button.copy(color = WxColor.red))
    }
}
