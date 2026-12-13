package com.wxlike.mobile.ui.v2.pages.cards

/**
 * 「卡包」页纯 Kotlin 逻辑（B-2 从 拆分前的合集文件 下沉；零 Compose、零 uniffi）。
 *
 * 本页为诚实阻塞态（BLOCKED）：card.* 无 FFI 方法、服务端无卡券/核销路由、无卡券媒体平面，
 * 不渲染任何伪造卡券。UiState 只承载阻塞说明文案与只读功能行，文案与旧 旧合集·CardsPage 逐字一致。
 */
data class CardsPageUiState(
    val title: String,
    val missingLayer: String,
    val detail: String,
    val blockedRows: List<Pair<String, String>>,
)

/** 构造「卡包」页阻塞态（纯函数，便于 JVM 单测断言文案与行数）。 */
fun cardsPageUiState(): CardsPageUiState = CardsPageUiState(
    title = "卡包",
    missingLayer = "FFI 无 card.* 方法（卡券列表/领取/核销均未导出）；服务端无卡券/核销路由；无卡券媒体平面。",
    detail = "当前版本不渲染任何演示卡券，也不提供领取、核销等写操作。",
    blockedRows = listOf(
        "领取卡券" to "领取缺 FFI card.claim 与服务端路由，当前不可用",
        "出示付款码/核销" to "核销缺 FFI card.verify 与支付媒体平面，当前不可用",
    ),
)
