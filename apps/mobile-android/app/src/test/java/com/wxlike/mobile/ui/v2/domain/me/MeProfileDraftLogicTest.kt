package com.wxlike.mobile.ui.v2.domain.me

import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * 资料编辑草稿纯逻辑单测（A-2）。
 *
 * 覆盖从 ProfileEditPage 下沉到 [MeProfileDraft] 的既有规则，保证 UI 去 FFI 后行为不变：
 *  - 输入即截断：名字 32、签名 120（不拦截空串）；
 *  - 保存归一化：名字 trim，签名原样提交（旧实现仅 name 走 draft.trim()）。
 */
class MeProfileDraftLogicTest {

    // 纯 JVM 单测：只依赖 kotlin-stdlib 与 JUnit4，不加载 Android Framework 或 uniffi 绑定。
    @Test
    fun nameInput_truncatedTo32() {
        val raw = "a".repeat(50)
        assertEquals(32, MeProfileDraft.limitInput(isName = true, raw).length)
    }

    @Test
    fun signatureInput_truncatedTo120() {
        val raw = "b".repeat(200)
        assertEquals(120, MeProfileDraft.limitInput(isName = false, raw).length)
    }

    @Test
    fun shortInput_unchanged() {
        assertEquals("abc", MeProfileDraft.limitInput(isName = true, "abc"))
        assertEquals("签名", MeProfileDraft.limitInput(isName = false, "签名"))
    }

    @Test
    fun nameSave_trimsWhitespace() {
        assertEquals("张三", MeProfileDraft.normalizeForSave(isName = true, draft = "  张三  "))
    }

    @Test
    fun signatureSave_keepsRawWithoutTrim() {
        // 旧实现签名分支直接提交 draft，不 trim（首尾空格保留），不得在下沉时"顺手"加 trim。
        assertEquals("  签名  ", MeProfileDraft.normalizeForSave(isName = false, draft = "  签名  "))
    }

    @Test
    fun nameAndSignature_useDifferentLimits() {
        assertEquals(32, MeProfileDraft.limitInput(isName = true, "x".repeat(100)).length)
        assertEquals(120, MeProfileDraft.limitInput(isName = false, "x".repeat(200)).length)
    }
}
