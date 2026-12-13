package com.wxlike.mobile.ui.v2.pages.profile

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import com.wxlike.mobile.ui.v2.LocalWxRepository
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxTopBar
import com.wxlike.mobile.ui.v2.data.me.MeRepositoryAdapter

/**
 * 「我的二维码」入口（B-2 从 拆分前的合集文件 拆出，归入 profile 域）。
 * 真实昵称/ID 经 MeRepository 三层读取（不直接 import uniffi）；名片码本身由扫码/同步代理接管，
 * 保存按钮仅给「演示数据」toast。导航语义不变：WxPage.MYCODE 仍由 WxNav 分发到本函数。
 */
@Composable
fun MyCodePage(nav: WxNav) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current
    val me = remember(repo) { repo?.let { MeRepositoryAdapter(it) } }
    var state by remember { mutableStateOf(MyCodePageUiState()) }

    // 个人名片码本身由扫码/同步代理接管（qrEncode/真机相机）；此处仅把昵称/ID 从已删除的演示对象改为真实 me()。
    LaunchedEffect(me) {
        val r = me ?: return@LaunchedEffect
        runCatching { r.me() }.onSuccess {
            state = state.copy(name = it.name, userId = it.userId, loading = false)
        }
    }

    WxScreen {
        WxTopBar("我的二维码", onBack = { nav.pop() })
        MyCodeContent(
            name = myCodeDisplayName(state.name),
            idLine = myCodeIdLine(state.userId),
            onSave = { toast("演示数据：保存图片未接入（EE-5/SE-2）") },
        )
    }
}
