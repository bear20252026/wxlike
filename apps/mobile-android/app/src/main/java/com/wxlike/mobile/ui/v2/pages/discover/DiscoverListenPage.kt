package com.wxlike.mobile.ui.v2.pages.discover

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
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
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewmodel.compose.viewModel
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.WxType

data class DiscoverListenUiState(
    val state: DiscoverUiState = DiscoverUiState.Unavailable(DiscoverPageKey.LISTEN.missingLayer),
)

class DiscoverListenViewModel : ViewModel() {
    private val _uiState = mutableStateOf(DiscoverListenUiState())
    val uiState: State<DiscoverListenUiState> = _uiState
}

/**
 * 听一听（视觉基准 06-listen.jpg）。
 * 浅色；返回 + 标题 + 个人页；灰圆角搜索；推荐歌曲双卡、推荐音乐人横滑 + 换一批、推荐专辑；
 * 底部迷你播放器「暂无歌曲」。无音乐目录/播放通道 → 骨架 + Unavailable，不用 Adele/周兰。
 */
@Composable
fun DiscoverListenPage(nav: WxNav) {
    val vm: DiscoverListenViewModel = viewModel()
    val state = vm.uiState.value.state
    val context = LocalContext.current

    DiscoverLightScaffold(
        title = "听一听",
        onBack = { nav.pop() },
        actions = {
            Box(Modifier.size(36.dp).clip(RoundedCornerShape(18.dp)).clickable {
                discoverToast(context, "个人页未接入：无音乐账号通道")
            }, contentAlignment = Alignment.Center) {
                Icon(WxIcons.Tab.Me, contentDescription = "个人页", tint = WxColor.ink, modifier = Modifier.size(23.dp))
            }
        },
    ) {
        Column(modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).background(WxColor.page)) {
            WxButtons.WxSearchFieldV3(
                value = "", onValueChange = {}, modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp),
                hint = "搜索", centered = true, onClick = { discoverToast(context, "音乐搜索未接入：无音乐目录接口") },
                trailing = { Icon(WxIcons.DiscoverMore.MusicNote, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(18.dp)) },
            )

            // 推荐歌曲：双卡骨架（无真实歌曲，灰色占位，不写歌名/歌手）
            DiscoverSectionTitle("推荐歌曲")
            Row(modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                ListenSongCard(Modifier.weight(1f), "暂无推荐歌曲")
                ListenSongCard(Modifier.weight(1f), "暂无推荐歌曲")
            }

            // 推荐音乐人：圆形头像横滑 + 换一批
            DiscoverSectionTitle(
                "推荐音乐人",
                trailing = {
                    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.clickable {
                        discoverToast(context, "换一批未接入：无音乐人推荐接口")
                    }) {
                        Icon(WxIcons.DiscoverMore.Refresh, contentDescription = "换一批", tint = WxColor.blueGray, modifier = Modifier.size(15.dp))
                        Spacer(Modifier.width(3.dp))
                        Text("换一批", color = WxColor.blueGray, fontSize = 12.sp)
                    }
                },
            )
            Row(
                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp),
                horizontalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                repeat(3) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        Box(Modifier.size(64.dp).clip(RoundedCornerShape(14.dp)).background(WxColor.field), contentAlignment = Alignment.Center) {
                            Icon(WxIcons.DiscoverMore.MusicNote, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(26.dp))
                        }
                        Spacer(Modifier.height(6.dp))
                        Text("暂无音乐人", color = WxColor.ink3, fontSize = 11.sp)
                    }
                }
            }

            // 推荐专辑
            DiscoverSectionTitle("推荐专辑", trailing = {
                Text("换一批", color = WxColor.blueGray, fontSize = 12.sp, modifier = Modifier.clickable {
                    discoverToast(context, "换一批未接入：无专辑推荐接口")
                })
            })
            Row(modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                repeat(2) { ListenSongCard(Modifier.weight(1f), "暂无专辑") }
            }

            Spacer(Modifier.height(16.dp))
            // 四态中的 Unavailable 说明（默认）；Loading/Empty/Failed 分支保留以满足四态
            when (state) {
                is DiscoverUiState.Loading -> Box(Modifier.fillMaxWidth().height(80.dp), contentAlignment = Alignment.Center) { Text("加载中…", color = WxColor.ink3, style = WxType.bodySm) }
                is DiscoverUiState.Failed -> DiscoverStateBody(state, WxIcons.Discover.Listen, "听一听")
                is DiscoverUiState.Empty -> DiscoverStateBody(state, WxIcons.Discover.Listen, "听一听")
                is DiscoverUiState.Unavailable -> DiscoverUnavailablePanel(
                    icon = WxIcons.Discover.Listen, title = "听一听", missingLayer = state.missingLayer,
                )
                is DiscoverUiState.Ready -> Unit
            }
            Spacer(Modifier.height(8.dp))
            ListenMiniPlayer()
        }
    }
}

@Composable
private fun ListenSongCard(modifier: Modifier, label: String) {
    Column(modifier = modifier) {
        Box(
            modifier = Modifier.fillMaxWidth().height(148.dp).clip(RoundedCornerShape(8.dp)).background(WxColor.field),
            contentAlignment = Alignment.Center,
        ) { Text(label, color = WxColor.ink3, fontSize = 12.sp) }
        Spacer(Modifier.height(6.dp))
        Text("—", color = WxColor.ink3, fontSize = 12.sp)
    }
}

@Composable
private fun ListenMiniPlayer() {
    Row(
        modifier = Modifier.fillMaxWidth().background(WxColor.chatBar).padding(horizontal = 14.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(38.dp).clip(RoundedCornerShape(6.dp)).background(WxColor.field), contentAlignment = Alignment.Center) {
            Icon(WxIcons.DiscoverMore.MusicNote, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(20.dp))
        }
        Spacer(Modifier.width(10.dp))
        Text(LISTEN_MINI_PLAYER_EMPTY, color = WxColor.ink2, fontSize = 14.sp, modifier = Modifier.weight(1f))
        Icon(WxIcons.Voice.Play, contentDescription = "播放", tint = WxColor.ink4, modifier = Modifier.size(22.dp))
    }
}
