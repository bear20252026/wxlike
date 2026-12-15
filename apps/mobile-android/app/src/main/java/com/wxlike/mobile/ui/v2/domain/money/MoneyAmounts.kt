package com.wxlike.mobile.ui.v2.domain.money

/**
 * 资金域金额纯函数（A-3 下沉，零 uniffi、零 Android 依赖，可直接 JVM 单测）。
 *
 * 硬约束：**全程不使用 Double/Float**。元输入只允许“整数元 + 最多两位角分”的数字字符串，
 * 解析为 [Long] 分；展示用整数除法/取模拼回，避免浮点误差。
 *
 * 行为与旧 `ui/v2/pages/money/MoneyFormat.kt` 的同名函数逐条一致（该对象保留为薄兼容门面，
 * 委托到这里），保证 UI 迁移后输入约束/展示格式不变。
 */
object MoneyAmounts {

    /**
     * 元输入字符串 → 分（[Long]）。
     * 接受 `12`、`12.3`、`12.34`、`.5`、`12.`；非法（多个小数点、超过两位小数、
     * 非数字、溢出、负数）返回 null。不做四舍五入，超过两位小数直接判非法（键盘只允许两位）。
     */
    fun yuanInputToCents(input: String): Long? {
        val t = input.trim()
        if (t.isEmpty()) return null
        // 接受：整数元（12）、元.角分（12.3 / 12.34）、前导点（.5）、尾随点（12.）；
        // 拒绝：多个小数点、超过两位小数、非数字、负数。matches 要求整串匹配。
        if (!t.matches(Regex("\\d+(\\.\\d{1,2})?|\\d+\\.|\\.\\d{1,2}"))) return null
        val parts = t.split(".")
        val yuan = parts.getOrNull(0)?.ifEmpty { "0" }?.toLongOrNull() ?: return null
        val fenRaw = parts.getOrNull(1).orEmpty()
        val fen = when {
            fenRaw.isEmpty() -> 0L // “12.” 视为 12.00
            fenRaw.length == 1 -> (fenRaw + "0").toLongOrNull() ?: return null // “12.3” → 30 分
            else -> fenRaw.toLongOrNull() ?: return null // 两位角分
        }
        val total = yuan * 100L + fen
        if (total < 0L) return null
        return total
    }

    /** 分 → 元展示字符串（`3000` → `30.00`）；负数按绝对值展示（与旧实现一致）。 */
    fun centsToYuan(cents: Long): String {
        val abs = kotlin.math.abs(cents)
        return "${abs / 100L}.${(abs % 100L).toString().padStart(2, '0')}"
    }

    /** 分 → 元整数部分与小数部分（大字号金额卡分段渲染）。 */
    fun centsToYuanParts(cents: Long?): Pair<String, String> {
        if (cents == null) return "0" to "00"
        val abs = kotlin.math.abs(cents)
        return (abs / 100L).toString() to (abs % 100L).toString().padStart(2, '0')
    }

    /** 分是否为正金额（UI 禁用 0/空金额按钮）。 */
    fun isPositiveCents(cents: Long?): Boolean = cents != null && cents > 0L

    /** 生成客户端幂等键（转账 create 重试复用；红包 create 由 FFI 内部生成）。 */
    fun newIdempotencyKey(prefix: String): String =
        "$prefix-${System.currentTimeMillis()}-${(0..999999).random()}"
}
