package com.wxlike.mobile.ui.v2.pages.money

import android.graphics.BitmapFactory
import android.net.Uri
import androidx.activity.compose.LocalActivityResultRegistryOwner
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxIconsV4
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import androidx.compose.runtime.LaunchedEffect

/**
 * 红包封面选择的进程内选择结果（仅本地 UI 状态）。
 * 服务端当前没有封面存储/下发接口，coverId 透传给 redpacket.create 但不会被持久化；
 * 因此这里不伪造“已保存到服务端”，只记录本次会话选中的本地默认封面。
 */
object MoneyCoverSelection {
    var selectedCoverId by mutableStateOf("default")
    var selectedCoverName by mutableStateOf("默认封面")
}

/**
 * 我的红包封面（截图 4）：制作我的封面 / 领封面 / 默认封面+使用 /
 * 没有更多封面 / 已失效封面；相册选择 action sheet（截图 5）。
 *
 * 真实缺口（如实标注）：
 * - 自定义封面上传/跨端保存：服务端无封面接口 → BLOCKED，仅本地预览；
 * - “领封面”活动：无活动接口 → 真实空态“没有更多封面”；
 * - 已失效封面：灰显不可用。
 */
@Composable
fun RedPacketCoverPage(nav: WxNav) {
    val toast = LocalWxToast.current
    var showAlbumSheet by remember { mutableStateOf(false) }
    var showLocalPreview by remember { mutableStateOf(false) }
    var pickedUri by remember { mutableStateOf<Uri?>(null) }
    var selectedId by remember { mutableStateOf(MoneyCoverSelection.selectedCoverId) }

    val registryOwner = LocalActivityResultRegistryOwner.current
    val imagePicker = if (registryOwner != null) {
        rememberLauncherForActivityResult(
            contract = ActivityResultContracts.PickVisualMedia(),
        ) { uri ->
            if (uri != null) {
                pickedUri = uri
                showLocalPreview = true
            }
        }
    } else null

    WxScreen(bg = WxColor.pageBg) {
        CoverHeader(title = "我的红包封面", onBack = { nav.pop() })
        Column(
            Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()),
        ) {
            // 顶部两个入口（截图 4）。
            Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                CoverEntryCard(
                    title = "制作我的封面",
                    icon = "＋",
                    modifier = Modifier.weight(1f),
                    onClick = { showAlbumSheet = true },
                )
                CoverEntryCard(
                    title = "领封面",
                    icon = "🎁",
                    modifier = Modifier.weight(1f),
                    onClick = { toast("没有更多封面：服务端暂无封面活动/领取接口（BLOCKED）") },
                )
            }

            Text("我的封面", style = WxType.section, modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 6.dp, bottom = 8.dp))

            // 默认封面（本地资源样式，不用网络图）。
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 12.dp).clip(RoundedCornerShape(12.dp)).background(WxColor.white).padding(14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                DefaultCoverThumb(Modifier.size(width = 72.dp, height = 96.dp))
                Spacer(Modifier.width(14.dp))
                Column(Modifier.weight(1f)) {
                    Text("默认封面", style = WxType.rowTitleSm)
                    Text("微信红包 · 通用", style = WxType.caption, modifier = Modifier.padding(top = 3.dp))
                    Text(
                        if (selectedId == "default") "使用中" else "未使用",
                        style = WxType.caption.copy(color = if (selectedId == "default") WxColor.switchOn else WxColor.ink3),
                        modifier = Modifier.padding(top = 6.dp),
                    )
                }
                Box(
                    Modifier
                        .clip(RoundedCornerShape(16.dp))
                        .background(if (selectedId == "default") WxColor.switchOn.copy(alpha = 0.12f) else WxColor.switchOn)
                        .clickable {
                            selectedId = "default"
                            MoneyCoverSelection.selectedCoverId = "default"
                            MoneyCoverSelection.selectedCoverName = "默认封面"
                            toast("已使用默认封面（仅本次会话生效）")
                        }
                        .padding(horizontal = 18.dp, vertical = 8.dp),
                ) {
                    Text(
                        if (selectedId == "default") "使用中" else "使用",
                        style = WxType.smallButton.copy(
                            color = if (selectedId == "default") WxColor.switchOn else Color.White,
                            fontWeight = FontWeight.Medium,
                        ),
                    )
                }
            }

            // 没有更多封面（截图 4）。
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp).clip(RoundedCornerShape(12.dp)).background(WxColor.white)
                    .clickable { toast("没有更多封面：服务端暂无封面列表/领取接口（BLOCKED）") }
                    .padding(horizontal = 16.dp, vertical = 16.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("没有更多封面了，去领取", style = WxType.body.copy(fontSize = 14.sp, color = WxColor.ink2), modifier = Modifier.weight(1f))
                Text("›", fontSize = 20.sp, color = WxColor.chevron)
            }

            Text("已失效的封面", style = WxType.section, modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 8.dp))
            // 已失效封面：灰显不可用（截图 4）。
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 12.dp).clip(RoundedCornerShape(12.dp)).background(WxColor.white).padding(14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(Modifier.size(width = 72.dp, height = 96.dp).clip(RoundedCornerShape(8.dp)).background(WxColor.placeholder), contentAlignment = Alignment.Center) {
                    Text("已失效", color = Color.White, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                }
                Spacer(Modifier.width(14.dp))
                Column(Modifier.weight(1f)) {
                    Text("过期封面", style = WxType.rowTitleSm.copy(color = WxColor.ink3))
                    Text("已失效，不可使用", style = WxType.caption.copy(color = WxColor.ink3), modifier = Modifier.padding(top = 3.dp))
                }
                Box(
                    Modifier.clip(RoundedCornerShape(16.dp)).background(WxColor.switchOff).padding(horizontal = 18.dp, vertical = 8.dp),
                ) { Text("已失效", style = WxType.smallButton.copy(color = WxColor.ink3)) }
            }
            Spacer(Modifier.height(24.dp))
        }
    }

    // 相册选择 action sheet（截图 5）。
    if (showAlbumSheet) {
        MoneyBottomSheet(onDismiss = { showAlbumSheet = false }) {
            Column(Modifier.fillMaxWidth().padding(12.dp)) {
                Box(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(WxColor.white)
                        .clickable {
                            showAlbumSheet = false
                            imagePicker?.launch(
                                PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                            )
                        }
                        .padding(vertical = 16.dp),
                    contentAlignment = Alignment.Center,
                ) { Text("从相册中选择", style = WxType.body.copy(fontSize = 16.sp)) }
                Spacer(Modifier.height(8.dp))
                Box(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(WxColor.white)
                        .clickable { showAlbumSheet = false }
                        .padding(vertical = 16.dp),
                    contentAlignment = Alignment.Center,
                ) { Text("取消", style = WxType.body.copy(fontSize = 16.sp, color = WxColor.ink2)) }
            }
        }
    }

    // 本地预览：明确标注暂不支持跨端保存。
    // pickedUri 是 by remember 委托属性，无法 smart cast；先拷到局部 val 再判空传参。
    val pickedUriValue = pickedUri
    if (showLocalPreview && pickedUriValue != null) {
        MoneyBottomSheet(onDismiss = { showLocalPreview = false }) {
            Column(Modifier.fillMaxWidth().padding(16.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Text("封面本地预览", style = WxType.navTitleSmall)
                Spacer(Modifier.height(12.dp))
                CoverPreviewImage(
                    uri = pickedUriValue,
                    modifier = Modifier.fillMaxWidth().height(220.dp).clip(RoundedCornerShape(10.dp)),
                )
                Spacer(Modifier.height(10.dp))
                MoneyBlockedNotice(
                    title = "暂不支持跨端保存",
                    reason = "服务端暂无红包封面上传/存储/下发接口（BLOCKED）。当前仅在本机预览，不会保存到服务端，也不会在其他设备生效。",
                )
                Spacer(Modifier.height(10.dp))
                Row(Modifier.fillMaxWidth()) {
                    Box(
                        Modifier.weight(1f).height(44.dp).clip(RoundedCornerShape(8.dp)).background(WxColor.field)
                            .clickable { showLocalPreview = false },
                        contentAlignment = Alignment.Center,
                    ) { Text("取消", style = WxType.button.copy(color = WxColor.ink)) }
                    Spacer(Modifier.width(12.dp))
                    Box(
                        Modifier.weight(1f).height(44.dp).clip(RoundedCornerShape(8.dp)).background(WxColor.switchOn)
                            .clickable {
                                // 自定义封面上传/存储为 BLOCKED：服务端沙箱白名单仅 "default"，
                                // 不能把 "local-preview" 当作 cover_id 发给 redpacket.create（会 400）。
                                // 这里只做本机预览，不改动将随 create 透传的 selectedCoverId。
                                showLocalPreview = false
                                toast("自定义封面未上传（BLOCKED）；发红包仍使用服务端默认封面")
                            },
                        contentAlignment = Alignment.Center,
                    ) { Text("仅本地使用", style = WxType.button) }
                }
            }
        }
    }
}

@Composable
private fun CoverEntryCard(title: String, icon: String, modifier: Modifier, onClick: () -> Unit) {
    Column(
        modifier = modifier.clip(RoundedCornerShape(12.dp)).background(WxColor.white).clickable(onClick = onClick).padding(vertical = 18.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(icon, fontSize = 26.sp)
        Spacer(Modifier.height(8.dp))
        Text(title, style = WxType.body.copy(fontSize = 14.sp))
    }
}

@Composable
private fun DefaultCoverThumb(modifier: Modifier = Modifier) {
    Box(
        modifier = modifier.clip(RoundedCornerShape(8.dp))
            .background(Brush.verticalGradient(listOf(Color(0xFFE8542F), Color(0xFFC83A1E)))),
        contentAlignment = Alignment.Center,
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text("微信红包", color = Color.White, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            Spacer(Modifier.height(4.dp))
            Text("¥", color = Color.White.copy(alpha = 0.9f), fontSize = 20.sp, fontWeight = FontWeight.Bold)
        }
    }
}

/** 本地相册图片预览（Bitmap 解码，不引入 Coil；仅本机预览，不上传）。 */
@Composable
private fun CoverPreviewImage(uri: Uri, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    var bitmap by remember { mutableStateOf<android.graphics.Bitmap?>(null) }
    LaunchedEffect(uri) {
        bitmap = runCatching {
            context.contentResolver.openInputStream(uri)?.use { input ->
                BitmapFactory.decodeStream(input)
            }
        }.getOrNull()
    }
    val bmp = bitmap
    if (bmp != null) {
        Image(
            bitmap = bmp.asImageBitmap(),
            contentDescription = "封面预览",
            contentScale = ContentScale.Crop,
            modifier = modifier,
        )
    } else {
        Box(modifier.background(WxColor.placeholder), contentAlignment = Alignment.Center) {
            Text("图片加载中…", style = WxType.caption.copy(color = Color.White))
        }
    }
}

@Composable
private fun CoverHeader(title: String, onBack: () -> Unit) {
    Row(Modifier.fillMaxWidth().background(WxColor.pageBg).padding(horizontal = 8.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(36.dp).clip(RoundedCornerShape(18.dp)).clickable(onClick = onBack), contentAlignment = Alignment.CenterStart) {
            androidx.compose.material3.Icon(WxIconsV4.Nav.ChevronLeft, contentDescription = "返回", tint = WxColor.ink, modifier = Modifier.size(24.dp))
        }
        Text(title, style = WxType.navTitleSmall, modifier = Modifier.weight(1f), textAlign = androidx.compose.ui.text.style.TextAlign.Center)
        Spacer(Modifier.width(36.dp))
    }
}
