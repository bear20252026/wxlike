package com.wxlike.mobile.ui.v2.pages.profile

/**
 * 「我的二维码」页纯 Kotlin 逻辑（B-2 从 拆分前的合集文件 下沉；零 Compose、零 uniffi）。
 *
 * 个人名片码契约缺 EE-5/SE-2：本页仅展示真实 me() 的昵称/ID + 200dp 灰块占位，
 * 保存图片只给「演示数据」提示。展示回退规则与旧 旧合集·MyCodePage 逐字一致。
 */
data class MyCodePageUiState(
    val name: String = "",
    val userId: String = "",
    val loading: Boolean = true,
)

/** 昵称展示：真实昵称为空时回退「我」（旧 `myName.ifBlank { "我" }`）。 */
fun myCodeDisplayName(name: String): String = name.ifBlank { "我" }

/** ID 行：真实 userId 为空时回退「未登录」（旧 `"ID：${myId.ifBlank { "未登录" }}"`）。 */
fun myCodeIdLine(userId: String): String = "ID：${userId.ifBlank { "未登录" }}"
