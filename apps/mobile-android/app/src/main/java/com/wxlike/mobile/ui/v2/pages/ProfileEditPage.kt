package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.ui.v2.LocalWxRepository
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxEmpty
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSettingsGroup
import com.wxlike.mobile.ui.v2.components.WxSettingsRow
import com.wxlike.mobile.ui.v2.components.WxSheet
import com.wxlike.mobile.ui.v2.data.me.MeRepositoryAdapter
import com.wxlike.mobile.ui.v2.domain.me.MeProfile
import com.wxlike.mobile.ui.v2.domain.me.MeProfileDraft
import kotlinx.coroutines.launch

/**
 * 个人资料（PROFILE_EDIT）。
 *
 * 真实数据只来自 `GET /api/me`，可写字段只有服务端支持的 name / avatar / signature。
 * 性别、地区、手机号没有服务端字段，页面不再展示；头像上传没有真正的媒体上传
 * 入口，仍保持中性占位并明确提示。保存失败原样显示错误，不做假成功。
 */
@Composable
fun ProfileEditPage(nav: WxNav) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current
    val scope = rememberCoroutineScope()
    // 资料编辑走 me domain 接口（A-2）：UI 不直接碰 FFI；adapter 由 CoreRepository 派生。
    val meRepo = remember(repo) { repo?.let { MeRepositoryAdapter(it) } }

    var profile by remember { mutableStateOf<MeProfile?>(null) }
    var loadError by remember { mutableStateOf<String?>(null) }
    var refreshKey by remember { mutableStateOf(0) }

    var editName by remember { mutableStateOf(false) }
    var editSignature by remember { mutableStateOf(false) }
    var draft by remember { mutableStateOf("") }
    var saveError by remember { mutableStateOf<String?>(null) }
    var saving by remember { mutableStateOf(false) }

    LaunchedEffect(meRepo, refreshKey) {
        val r = meRepo ?: return@LaunchedEffect
        loadError = null
        runCatching { r.me() }
            .onSuccess { profile = it }
            .onFailure { loadError = it.message ?: it.toString() }
    }

    fun openEditor(name: Boolean) {
        val p = profile ?: return
        draft = if (name) p.name else p.signature
        saveError = null
        if (name) editName = true else editSignature = true
    }

    fun save(name: Boolean) {
        val r = meRepo ?: return
        if (saving) return
        saving = true
        saveError = null
        scope.launch {
            runCatching {
                // 名字保存前 trim，签名原样提交（与旧实现一致）；长度上限在输入时已截断。
                if (name) {
                    r.updateProfile(name = MeProfileDraft.normalizeForSave(true, draft))
                } else {
                    r.updateProfile(signature = MeProfileDraft.normalizeForSave(false, draft))
                }
            }.onSuccess {
                profile = it
                editName = false
                editSignature = false
                toast("已保存")
            }.onFailure {
                saveError = it.message ?: it.toString()
            }
            saving = false
        }
    }

    WxScreen(bg = WxColor.pageBg) {
        WxNavBar("个人资料", onBack = { nav.pop() })

        when {
            repo == null -> WxEmpty(title = "核心未就绪", desc = "没有打开本地核心，不显示演示资料。")
            loadError != null -> Column(
                Modifier.weight(1f).fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                WxEmpty(title = "资料加载失败", desc = loadError)
                WxButtons.WxGreenButton(
                    text = "重试",
                    onClick = { refreshKey += 1 },
                    modifier = Modifier.padding(horizontal = 32.dp).fillMaxWidth(),
                )
            }
            profile == null -> Box(
                Modifier.weight(1f).fillMaxWidth(),
                contentAlignment = Alignment.Center,
            ) {
                CircularProgressIndicator(color = WxColor.green)
            }
            else -> {
                val p = profile!!
                Column(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxWidth()
                        .verticalScroll(rememberScrollState()),
                ) {
                    WxSettingsGroup(gapTop = 0.dp) {
                        WxSettingsRow(
                            label = "头像",
                            onClick = { toast("未实现：头像上传/加载器未接") },
                            trailing = {
                                Box(
                                    modifier = Modifier
                                        .size(32.dp)
                                        .clip(RoundedCornerShape(6.dp))
                                        .background(WxColor.placeholder),
                                )
                            },
                        )
                        WxSettingsRow(
                            label = "名字",
                            value = p.name.ifBlank { "未设置" },
                            onClick = { openEditor(name = true) },
                        )
                        WxSettingsRow(
                            label = "用户 ID",
                            value = p.userId,
                            onClick = { toast("用户 ID 不可修改") },
                        )
                        WxSettingsRow(
                            label = "签名",
                            value = p.signature.ifBlank { "未填写" },
                            onClick = { openEditor(name = false) },
                        )
                        WxSettingsRow(
                            label = "性别",
                            value = "服务端未提供",
                            onClick = { toast("未实现：服务端 profile 没有性别字段") },
                        )
                        WxSettingsRow(
                            label = "地区",
                            value = "服务端未提供",
                            onClick = { toast("未实现：服务端 profile 没有地区字段") },
                        )
                        WxSettingsRow(
                            label = "手机号",
                            value = "服务端未提供",
                            onClick = { toast("未实现：服务端 profile 没有手机号字段") },
                            showDivider = false,
                        )
                    }

                    Spacer(Modifier.height(8.dp))

                    WxSettingsGroup {
                        WxSettingsRow(
                            label = "我的二维码",
                            value = "未实现",
                            onClick = { toast("未实现：个人名片二维码") },
                        )
                        WxSettingsRow(
                            label = "来电铃声",
                            value = "未实现",
                            onClick = { toast("未实现：铃声设置") },
                        )
                        WxSettingsRow(
                            label = "我的地址",
                            value = "未实现",
                            onClick = { toast("未实现：地址簿") },
                            showDivider = false,
                        )
                    }

                    Spacer(Modifier.height(16.dp))
                }
            }
        }

        WxSheet(
            visible = editName || editSignature,
            onDismiss = { if (!saving) { editName = false; editSignature = false } },
        ) {
            val isName = editName
            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp)) {
                Text(if (isName) "修改名字" else "修改签名", style = WxType.bigTitle)
                Spacer(Modifier.height(12.dp))
                WxButtons.WxSearchFieldV3(
                    value = draft,
                    onValueChange = { draft = MeProfileDraft.limitInput(isName, it) },
                    hint = if (isName) "名字" else "签名",
                    height = 44.dp,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (saveError != null) {
                    Text(
                        saveError.orEmpty(),
                        style = WxType.caption.copy(color = WxColor.red),
                        modifier = Modifier.padding(top = 8.dp),
                    )
                }
                Spacer(Modifier.height(14.dp))
                WxButtons.WxGreenButton(
                    text = if (saving) "保存中…" else "保存",
                    onClick = { save(isName) },
                    modifier = Modifier.fillMaxWidth(),
                    enabled = !saving,
                )
                Spacer(Modifier.height(8.dp))
                androidx.compose.material3.TextButton(
                    onClick = { if (!saving) { editName = false; editSignature = false } },
                ) { Text("取消") }
            }
        }
    }
}
