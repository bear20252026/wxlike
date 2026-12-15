package com.wxlike.mobile.ui.v2.domain.money

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 资金域金额纯逻辑单测（A-3）。
 *
 * 覆盖从旧 MoneyFormat 下沉到 [MoneyAmounts] 的“元输入 ↔ 整数分”规则，保证 UI 去 FFI 后
 * 金额解析/展示行为不变，且全程无 Double/Float：
 *  - 合法输入：整数元、一位/两位小数、`.5`、`12.`、去空白；
 *  - 非法输入：空串、非数字、超过两位小数、多个小数点、负数；
 *  - 分→元展示：整数除法/取模补零，负数按绝对值（与旧实现一致）；
 *  - 正金额判定与幂等键前缀。
 */
class MoneyAmountsLogicTest {

    @Test
    fun yuanInput_plainInteger_yuanToCents() {
        assertEquals(1200L, MoneyAmounts.yuanInputToCents("12"))
        assertEquals(0L, MoneyAmounts.yuanInputToCents("0"))
        assertEquals(100L, MoneyAmounts.yuanInputToCents("1"))
    }

    @Test
    fun yuanInput_oneDecimal_padsFen() {
        assertEquals(1230L, MoneyAmounts.yuanInputToCents("12.3"))
        assertEquals(50L, MoneyAmounts.yuanInputToCents("0.5"))
        assertEquals(5L, MoneyAmounts.yuanInputToCents("0.05"))
    }

    @Test
    fun yuanInput_twoDecimals_exact() {
        assertEquals(1234L, MoneyAmounts.yuanInputToCents("12.34"))
        assertEquals(1L, MoneyAmounts.yuanInputToCents("0.01"))
        assertEquals(9999L, MoneyAmounts.yuanInputToCents("99.99"))
    }

    @Test
    fun yuanInput_leadingDotAndTrailingDot_accepted() {
        assertEquals(50L, MoneyAmounts.yuanInputToCents(".5"))
        assertEquals(1200L, MoneyAmounts.yuanInputToCents("12."))
    }

    @Test
    fun yuanInput_trimsWhitespace() {
        assertEquals(1234L, MoneyAmounts.yuanInputToCents("  12.34  "))
    }

    @Test
    fun yuanInput_invalid_returnsNull() {
        assertNull(MoneyAmounts.yuanInputToCents(""))
        assertNull(MoneyAmounts.yuanInputToCents("   "))
        assertNull(MoneyAmounts.yuanInputToCents("abc"))
        assertNull(MoneyAmounts.yuanInputToCents("12.345"))
        assertNull(MoneyAmounts.yuanInputToCents("12.3.4"))
        assertNull(MoneyAmounts.yuanInputToCents("12a"))
        assertNull(MoneyAmounts.yuanInputToCents("-1"))
        assertNull(MoneyAmounts.yuanInputToCents("12.34.5"))
    }

    @Test
    fun centsToYuan_formatsWithTwoDecimals() {
        assertEquals("30.00", MoneyAmounts.centsToYuan(3000L))
        assertEquals("0.05", MoneyAmounts.centsToYuan(5L))
        assertEquals("0.00", MoneyAmounts.centsToYuan(0L))
        assertEquals("1.00", MoneyAmounts.centsToYuan(100L))
        assertEquals("99.99", MoneyAmounts.centsToYuan(9999L))
    }

    @Test
    fun centsToYuan_negativeUsesAbsLikeLegacy() {
        // 旧 MoneyFormat.centsToYuan 对负数取绝对值展示，保持一致（符号由流水方向另行表达）。
        assertEquals("30.00", MoneyAmounts.centsToYuan(-3000L))
    }

    @Test
    fun centsToYuanParts_splitsIntegerAndFen() {
        assertEquals("30" to "00", MoneyAmounts.centsToYuanParts(3000L))
        assertEquals("0" to "05", MoneyAmounts.centsToYuanParts(5L))
        assertEquals("0" to "00", MoneyAmounts.centsToYuanParts(0L))
    }

    @Test
    fun centsToYuanParts_null_returnsZero() {
        assertEquals("0" to "00", MoneyAmounts.centsToYuanParts(null))
    }

    @Test
    fun isPositiveCents_onlyStrictlyPositive() {
        assertTrue(MoneyAmounts.isPositiveCents(1L))
        assertTrue(MoneyAmounts.isPositiveCents(100L))
        assertFalse(MoneyAmounts.isPositiveCents(0L))
        assertFalse(MoneyAmounts.isPositiveCents(-1L))
        assertFalse(MoneyAmounts.isPositiveCents(null))
    }

    @Test
    fun idempotencyKey_hasPrefixAndNonEmpty() {
        val key = MoneyAmounts.newIdempotencyKey("transfer")
        assertTrue(key.startsWith("transfer-"))
        assertTrue(key.length > "transfer-".length)
    }
}
