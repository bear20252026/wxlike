package com.wxlike.mobile.ui.v2.data.me

import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.ui.v2.domain.me.MeProfile
import com.wxlike.mobile.ui.v2.domain.me.MeRepository

/**
 * 「我」页 / 资料编辑域仓库的 UI 层适配入口（A-2，照抄 A-1 ChatRepositoryAdapter）。
 *
 * 本类位于 `ui/v2/data/me`，**不 import uniffi**：它只把 domain 接口调用委托给
 * [CoreRepository] 的 me 投影方法（`meDomain*`），FFI ↔ domain 映射全部在 data 层
 * `com.wxlike.mobile.data.me.MeMappers` 完成。UI（MePage / ProfileEditPage）只依赖
 * [MeRepository] 接口与 `ui.v2.domain.me.*` 模型。
 *
 * 构造方式：UI 已持有 `CoreRepository`（LocalWxRepository），用
 * `remember(repo) { repo?.let { MeRepositoryAdapter(it) } }` 派生即可，无需改导航/DI。
 */
class MeRepositoryAdapter(
    private val core: CoreRepository,
) : MeRepository {

    override suspend fun me(): MeProfile = core.meDomainProfile()

    override suspend fun updateProfile(name: String?, signature: String?): MeProfile =
        core.meUpdateProfile(name = name, signature = signature)
}
