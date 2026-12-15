package com.wxlike.mobile.data.model

/**
 * 「我」页头部 UiModel（架构边界 D6：ui 层只依赖该不可变模型，不直接 import uniffi FFI 记录）。
 *
 * 来源 `CoreRepository.meProfile()` → `me()`（FfiProfile）。
 * 注意：当前 FfiProfile **没有 wxId/微信号字段**，故 [wxId] 恒为空串，UI 不得伪造微信号；
 * 头部仅展示真实 [userId]（服务端 user_id）与 [displayName]（name 缺省回退 userId）。
 */
data class MeProfileUiModel(
    /** 服务端 user_id（16 位十六进制），真实存在时用于「ID：…」行。 */
    val userId: String,
    /** 展示名：name 非空用 name，否则回退 userId；mapper 已算好，UI 不再猜。 */
    val displayName: String,
    val avatar: String = "",
    val signature: String = "",
    /** 微信号：FfiProfile 无该字段，恒为 ""；保留字段位以便未来 FFI 补齐后只改 mapper。 */
    val wxId: String = "",
) {
    /** 是否拿到了可展示的真实资料（name 或 userId 任一非空）。 */
    val hasProfile: Boolean get() = displayName.isNotBlank() || userId.isNotBlank()
}
