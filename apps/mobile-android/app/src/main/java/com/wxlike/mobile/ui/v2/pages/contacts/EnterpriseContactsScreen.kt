package com.wxlike.mobile.ui.v2.pages.contacts

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.components.WxTopBar
import kotlinx.coroutines.CoroutineScope

data class EnterpriseContactsUiState(
    val status: ContactsStatus = ContactsStatus.UNAVAILABLE,
)

/** 企业联系人 StateHolder（D7）：无 enterprise FFI 通道，固定 UNAVAILABLE，不硬编码公司/姓名。 */
class EnterpriseContactsStateHolder(
    @Suppress("unused") private val repo: CoreRepository?,
    @Suppress("unused") private val scope: CoroutineScope,
) : ContactsStateHolder<EnterpriseContactsUiState>(EnterpriseContactsUiState()) {
    fun load() = update { copy(status = ContactsStatus.UNAVAILABLE) }
}

/** 企业联系人（截图 08）：按公司名灰带分组 + 头像/姓名/职务；当前无通道 → 诚实空态。 */
@Composable
fun EnterpriseContactsScreen(nav: WxNav) {
    val repo = com.wxlike.mobile.ui.v2.LocalWxRepository.current
    val scope = rememberCoroutineScope()
    val holder = remember(repo) { EnterpriseContactsStateHolder(repo, scope) }
    val state by holder.state.collectAsState()
    LaunchedEffect(Unit) { holder.load() }

    Column(Modifier.fillMaxSize().background(WxColor.page)) {
        WxTopBar(title = "企业联系人", onBack = { nav.pop() })
        ContactsStateBody(
            status = state.status,
            onRetry = holder::load,
            unavailableTitle = "暂无企业联系人",
            unavailableReason = ENTERPRISE_UNAVAILABLE_REASON,
        ) {
            // 通道接入后在此渲染按公司名分组的行（头像 + 姓名/职务），当前不可达。
        }
    }
}
