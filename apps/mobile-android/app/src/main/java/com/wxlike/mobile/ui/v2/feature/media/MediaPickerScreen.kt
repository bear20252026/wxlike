package com.wxlike.mobile.ui.v2.feature.media

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.viewmodel.compose.viewModel
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxSwitch
import com.wxlike.mobile.ui.v2.pages.discover.platform.rememberDiscoverPlatform

/**
 * 全屏媒体选择页（Phase 1，D7：一页一文件 + [MediaPickerViewModel] + [MediaPickerUiState]）。
 *
 * 视觉按原图：顶部关闭 + “图片和视频”下拉；全屏 3 列网格 + 选中圆圈；
 * 底部“预览 / 原图开关 / 发送(N)”。
 *
 * 相册来源：**复用** `discover/platform` 的 Photo Picker（[rememberDiscoverPlatform]），
 * 不建第二套 ActivityResult/相册实现；多选上限与“原图”开关由 [MediaSelectionLogic] 真实裁决。
 * 本页不直接发送：[onSend] 由调用方（Phase 2 聊天附件面板）注入真实上传；为 null 时明确阻塞。
 */
@Composable
fun MediaPickerScreen(
    nav: WxNav,
    onSend: ((MediaSendPayload) -> Unit)? = null,
) {
    val toast = LocalWxToast.current
    val vm: MediaPickerViewModel = viewModel()
    val state by vm.uiState.collectAsState()
    val notice by vm.notice.collectAsState()
    val platform = rememberDiscoverPlatform()
    var filterOpen by remember { mutableStateOf(false) }
    var previewOpen by remember { mutableStateOf(false) }

    androidx.compose.runtime.LaunchedEffect(notice) {
        if (!notice.isNullOrBlank()) {
            toast(notice!!)
            vm.consumeNotice()
        }
    }

    Box(Modifier.fillMaxSize().background(Color(0xFF0E0E10))) {
        Column(Modifier.fillMaxSize()) {
            MediaTopBar(
                filter = (state as? MediaPickerUiState.Ready)?.filter ?: MediaFilter.ALL,
                filterOpen = filterOpen,
                onFilterOpen = { filterOpen = true },
                onFilterDismiss = { filterOpen = false },
                onFilterSelect = { vm.setFilter(it); filterOpen = false },
                onClose = { nav.pop() },
                onAdd = {
                    vm.setLoading()
                    platform.album.pickImage { result ->
                        vm.addPickedUris(listOfNotNull(result.uri))
                    }
                },
            )

            Box(Modifier.weight(1f).fillMaxWidth()) {
                when (val s = state) {
                    is MediaPickerUiState.Loading -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        CircularProgressIndicator(color = Color.White, modifier = Modifier.size(28.dp))
                    }
                    is MediaPickerUiState.Failed -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        Text(s.message, color = Color.White.copy(alpha = 0.8f), fontSize = 14.sp)
                    }
                    MediaPickerUiState.Empty -> EmptyGrid(onAdd = {
                        vm.setLoading()
                        platform.album.pickImage { result -> vm.addPickedUris(listOfNotNull(result.uri)) }
                    })
                    is MediaPickerUiState.Ready -> MediaGrid(
                        items = s.visible,
                        selectedIds = s.selection.selectedIds,
                        onToggle = vm::toggle,
                    )
                }
            }

            val ready = state as? MediaPickerUiState.Ready
            MediaBottomBar(
                count = ready?.selection?.count ?: 0,
                original = ready?.selection?.original ?: false,
                allowOriginal = vm.config.allowOriginal,
                onToggleOriginal = vm::setOriginal,
                onPreview = { if ((ready?.selection?.count ?: 0) > 0) previewOpen = true else toast("请先选择媒体") },
                onSend = {
                    val payload = vm.send() ?: return@MediaBottomBar
                    if (onSend != null) {
                        onSend(payload)
                    } else {
                        toast("发送到会话由 Phase 2 聊天附件面板接入（分片上传 + sendImage），当前未发送。")
                    }
                },
            )
        }

        // 预览浮层在外层 Box（覆盖全屏），需在此重新取 Ready（Column 内的 ready 不出作用域）。
        val previewReady = state as? MediaPickerUiState.Ready
        if (previewOpen && previewReady != null) {
            PreviewOverlay(
                items = previewReady.items.filter { it.id in previewReady.selection.selectedIds },
                original = previewReady.selection.original,
                onClose = { previewOpen = false },
            )
        }
    }
}

@Composable
private fun MediaTopBar(
    filter: MediaFilter,
    filterOpen: Boolean,
    onFilterOpen: () -> Unit,
    onFilterDismiss: () -> Unit,
    onFilterSelect: (MediaFilter) -> Unit,
    onClose: () -> Unit,
    onAdd: () -> Unit,
) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(40.dp).clickable(onClick = onClose), contentAlignment = Alignment.Center) {
            Icon(WxIcons.Nav.Close, contentDescription = "关闭", tint = Color.White, modifier = Modifier.size(24.dp))
        }
        Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.clickable(onClick = onFilterOpen)) {
                Text(filter.label, color = Color.White, fontSize = 16.sp, fontWeight = FontWeight.Medium)
                Icon(WxIcons.Nav.ChevronDown, contentDescription = "切换类型", tint = Color.White, modifier = Modifier.size(18.dp))
            }
            DropdownMenu(expanded = filterOpen, onDismissRequest = onFilterDismiss) {
                MediaFilter.entries.forEach { f ->
                    DropdownMenuItem(text = { Text(f.label) }, onClick = { onFilterSelect(f) })
                }
            }
        }
        Box(Modifier.size(40.dp).clickable(onClick = onAdd), contentAlignment = Alignment.Center) {
            Icon(WxIcons.Nav.Plus, contentDescription = "从相册添加", tint = Color.White, modifier = Modifier.size(24.dp))
        }
    }
}

@Composable
private fun MediaGrid(items: List<MediaPickItem>, selectedIds: List<String>, onToggle: (String) -> Unit) {
    LazyVerticalGrid(
        columns = GridCells.Fixed(3),
        modifier = Modifier.fillMaxSize().padding(2.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        items(items, key = { it.id }) { item ->
            val selected = item.id in selectedIds
            Box(
                Modifier.aspectRatio(1f).background(Color(0xFF1C1C1F)).clickable { onToggle(item.id) },
                contentAlignment = Alignment.Center,
            ) {
                // 无图片解码依赖：用类型占位 + uri 末段，不显示假缩略图。
                Icon(
                    if (item.kind == MediaKind.VIDEO) WxIcons.Media.Images else WxIcons.Media.Image,
                    contentDescription = null, tint = Color.White.copy(alpha = 0.35f), modifier = Modifier.size(34.dp),
                )
                Text(
                    item.uri.substringAfterLast('/').take(12),
                    color = Color.White.copy(alpha = 0.4f), fontSize = 9.sp, maxLines = 1,
                    modifier = Modifier.align(Alignment.BottomStart).padding(4.dp), overflow = TextOverflow.Ellipsis,
                )
                Box(
                    Modifier.align(Alignment.TopEnd).padding(6.dp).size(22.dp).clip(RoundedCornerShape(11.dp))
                        .background(if (selected) Color(0xFF07C160) else Color(0x66000000)),
                    contentAlignment = Alignment.Center,
                ) {
                    if (selected) Icon(WxIcons.Media.CheckCircle, contentDescription = "已选", tint = Color.White, modifier = Modifier.size(18.dp))
                }
            }
        }
    }
}

@Composable
private fun EmptyGrid(onAdd: () -> Unit) {
    Column(Modifier.fillMaxSize().padding(32.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
        Icon(WxIcons.Media.Images, contentDescription = null, tint = Color.White.copy(alpha = 0.4f), modifier = Modifier.size(52.dp))
        Spacer(Modifier.height(14.dp))
        Text("网格为空", color = Color.White.copy(alpha = 0.85f), fontSize = 15.sp)
        Spacer(Modifier.height(6.dp))
        Text("点击右上角 + 从系统相册选择（Photo Picker）", color = Color.White.copy(alpha = 0.55f), fontSize = 12.sp)
        Spacer(Modifier.height(18.dp))
        Box(Modifier.clip(RoundedCornerShape(8.dp)).background(Color(0xFF07C160)).clickable(onClick = onAdd).padding(horizontal = 22.dp, vertical = 10.dp)) {
            Text("选择图片和视频", color = Color.White, fontSize = 14.sp)
        }
    }
}

@Composable
private fun MediaBottomBar(
    count: Int,
    original: Boolean,
    allowOriginal: Boolean,
    onToggleOriginal: (Boolean) -> Unit,
    onPreview: () -> Unit,
    onSend: () -> Unit,
) {
    Row(
        Modifier.fillMaxWidth().background(Color(0xFF161618)).padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("预览", color = if (count > 0) Color.White else Color.White.copy(alpha = 0.4f), fontSize = 15.sp,
            modifier = Modifier.clickable(enabled = count > 0, onClick = onPreview))
        Spacer(Modifier.weight(1f))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("原图", color = if (allowOriginal) Color.White else Color.White.copy(alpha = 0.4f), fontSize = 14.sp)
            Spacer(Modifier.width(6.dp))
            WxSwitch(checked = original && allowOriginal, onCheckedChange = onToggleOriginal)
        }
        Spacer(Modifier.width(16.dp))
        Box(
            Modifier.clip(RoundedCornerShape(8.dp))
                .background(if (count > 0) Color(0xFF07C160) else Color(0xFF3A3A3C))
                .clickable(enabled = count > 0, onClick = onSend)
                .padding(horizontal = 20.dp, vertical = 9.dp),
        ) { Text(if (count > 0) "发送($count)" else "发送", color = Color.White, fontSize = 15.sp, fontWeight = FontWeight.Medium) }
    }
}

@Composable
private fun PreviewOverlay(items: List<MediaPickItem>, original: Boolean, onClose: () -> Unit) {
    Box(Modifier.fillMaxSize().background(Color(0xCC000000)).clickable(onClick = onClose), contentAlignment = Alignment.Center) {
        Column(
            Modifier.fillMaxWidth().padding(24.dp).clip(RoundedCornerShape(12.dp)).background(Color(0xFF1C1C1F)).padding(16.dp),
        ) {
            Text("已选 ${items.size} 项 · 原图${if (original) "开" else "关"}", color = Color.White, fontSize = 15.sp, fontWeight = FontWeight.Medium)
            Spacer(Modifier.height(10.dp))
            items.forEach { item ->
                Text("• ${item.uri}", color = Color.White.copy(alpha = 0.75f), fontSize = 12.sp, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(vertical = 2.dp))
            }
            Spacer(Modifier.height(12.dp))
            Text("大图解码/预览由 Phase 2 媒体加载接入；当前展示真实选中 URI。", color = Color.White.copy(alpha = 0.5f), fontSize = 11.sp)
            Spacer(Modifier.height(10.dp))
            Box(Modifier.align(Alignment.End).clip(RoundedCornerShape(8.dp)).background(Color(0xFF07C160)).clickable(onClick = onClose).padding(horizontal = 18.dp, vertical = 8.dp)) {
                Text("关闭", color = Color.White, fontSize = 14.sp)
            }
        }
    }
}
