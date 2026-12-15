package com.wxlike.mobile.ui.v2.domain.me

/**
 * 「我」页 / 资料编辑域仓库接口（A-2，照抄 A-1 ChatRepository 三层范式）。
 *
 * UI（MePage / ProfileEditPage）只依赖本接口与 [MeProfile] 值类型，不 import 任何 `uniffi`
 * 类型。实现位于 `ui/v2/data/me/MeRepositoryAdapter`（FFI-free 适配层），它委托
 * `com.wxlike.mobile.data.CoreRepository` 的 me 投影方法（`meDomain*`）；FFI ↔ domain 映射在
 * `com.wxlike.mobile.data.me.MeMappers`（data 层允许 import FFI）。
 *
 * 约定：
 * - 所有方法均为 suspend（底层 FFI 为阻塞 IO，由 data 层切到 Dispatchers.IO）。
 * - 失败原样抛出 `com.wxlike.mobile.core.CoreFailure`（或异常），UI 落真实错误态，不造假成功。
 * - 当前可写字段只有 name / signature（头像上传未接，avatar 不经过本接口提交）。
 */
interface MeRepository {

    /** 读取当前登录用户资料（真实 `GET /api/me`；失败原样抛出，UI 落加载失败态）。 */
    suspend fun me(): MeProfile

    /**
     * 更新本人资料；[name] / [signature] 为 null 表示本次不修改该字段。
     * 成功返回服务端最新资料（与旧 `updateProfile` 回执一致）。
     */
    suspend fun updateProfile(name: String? = null, signature: String? = null): MeProfile
}
