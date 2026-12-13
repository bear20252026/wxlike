package com.wxlike.mobile.ui.v2.domain.me

/**
 * 「我」页 / 资料编辑域模型（A-2，架构边界 D6）。
 *
 * 本包只放 Kotlin 值类型与纯逻辑，**禁止 import uniffi**：FFI `FfiProfile` 只允许出现在
 * `com.wxlike.mobile.data.me.MeMappers`（data 层），由它投影成本文件的稳定模型。
 * UI（MePage / ProfileEditPage）只依赖这里的类型与 [MeRepository] 接口，FFI 字段改名只影响 mapper。
 *
 * 字段与 FFI 简单名刻意保持一致（userId/name/avatar/signature），降低 UI 迁移 diff；
 * 与更早的 `data.model.MeProfileUiModel`（供 ui/v2/pages/profile/MeHomeScreen 使用）并存，
 * 本模型服务 A-2 迁移的 MePage/ProfileEditPage，后续域收敛时再合并。
 */
data class MeProfile(
    /** 服务端 user_id（16 位十六进制）；真实存在时用于「ID：…」行。 */
    val userId: String,
    /**
     * 服务端原始昵称（可能为空串）。UI 沿用旧 MePage/ProfileEditPage 的既有回退规则
     * （name 非空才展示，否则走状态文案 / 「未设置」），mapper 不替 UI 决定展示名。
     */
    val name: String,
    val avatar: String = "",
    val signature: String = "",
)

/**
 * 资料编辑草稿纯逻辑（从 ProfileEditPage 内联表达式下沉，行为与旧 UI 逐字一致）。
 *
 * 旧实现规则（不得在下沉时"顺手加校验"改变行为）：
 *  - 输入即截断：名字最多 32 字符、签名最多 120 字符（`take`，不拦截空串）；
 *  - 保存时仅名字走 `trim()`，签名保持原样（旧代码签名分支是 `draft` 原样提交）。
 */
object MeProfileDraft {
    const val NAME_MAX_LENGTH = 32
    const val SIGNATURE_MAX_LENGTH = 120

    /** 输入框值变化时的长度上限：名字 32、签名 120（与旧 `it.take(32)/it.take(120)` 一致）。 */
    fun limitInput(isName: Boolean, raw: String): String =
        if (isName) raw.take(NAME_MAX_LENGTH) else raw.take(SIGNATURE_MAX_LENGTH)

    /** 保存前归一化：名字 trim，签名原样（与旧 `draft.trim()` / `draft` 分支一致）。 */
    fun normalizeForSave(isName: Boolean, draft: String): String =
        if (isName) draft.trim() else draft
}
