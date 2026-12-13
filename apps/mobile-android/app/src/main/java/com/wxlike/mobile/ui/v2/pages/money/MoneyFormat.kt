package com.wxlike.mobile.ui.v2.pages.money

import com.wxlike.mobile.core.CoreFailure

/**
 * 资金域纯函数工具：金额字符串最小单位（分）↔ 元输入。
 *
 * 硬约束：**全程不使用 Double/Float**。元输入只允许“整数元 + 最多两位角分”的
 * 数字字符串，解析为 Long 分；展示时用整数除法/取模拼回，避免浮点误差。
 */
object MoneyFormat {

    /**
     * 元输入字符串 → 分字符串。
     * 接受 `12`、`12.3`、`12.34`、`.5`、`12.`；非法（含多个小数点、超过两位小数、
     * 非数字、溢出）返回 null。不做四舍五入，超过两位小数直接判非法（键盘只允许两位）。
     */
    fun yuanInputToCents(input: String): String? {
        val t = input.trim()
        if (t.isEmpty()) return null
        if (!t.matches(Regex("\\d+(\\.\\d{1,2})?"))) return null
        val parts = t.split(".")
        val yuanPart = parts[0].ifEmpty { "0" }
        val fenPart = when {
            parts.size == 1 -> "00"
            parts[1].length == 1 -> parts[1] + "0"
            else -> parts[1].take(2)
        }
        val yuan = yuanPart.toLongOrNull() ?: return null
        val fen = fenPart.toLongOrNull() ?: return null
        val total = yuan * 100 + fen
        if (total < 0L) return null
        return total.toString()
    }

    /** 分字符串 → 元展示字符串（`3000` → `30.00`）；非法按 0.00 处理（不伪造服务端值）。 */
    fun centsToYuan(cents: String?): String {
        val n = cents?.toLongOrNull() ?: return "0.00"
        val abs = kotlin.math.abs(n)
        return "${abs / 100}.${(abs % 100).toString().padStart(2, '0')}"
    }

    /** 分字符串 → 元整数部分与小数部分（大字号金额卡分段渲染）。 */
    fun centsToYuanParts(cents: String?): Pair<String, String> {
        val n = cents?.toLongOrNull() ?: return "0" to "00"
        val abs = kotlin.math.abs(n)
        return (abs / 100).toString() to (abs % 100).toString().padStart(2, '0')
    }

    /** 分字符串是否为正金额（UI 禁用 0/空金额按钮）。 */
    fun isPositiveCents(cents: String?): Boolean {
        val n = cents?.toLongOrNull() ?: return false
        return n > 0L
    }

    /**
     * 把 [CoreFailure]（尤其 [CoreFailure.Commerce] 的稳定 code）映射为真实中文提示。
     * 文案只描述服务端真实返回的失败，不兜底假装成功。
     */
    fun commerceErrorText(e: Throwable): String = when (e) {
        is CoreFailure.Commerce -> when (e.code) {
            "INSUFFICIENT_FUNDS" -> "余额不足。外部充值渠道未接入（BLOCKED），请联系管理员或使用沙箱注资。"
            "NOT_PAYEE" -> "你不是该转账的收款人（或不是该群成员），无法执行此操作。"
            "INVALID_AMOUNT" -> "金额或参数不合法，请检查金额、个数与说明后重试。"
            "DUPLICATE" -> "操作重复或红包已被领完，请刷新状态后再试。"
            "NOT_FOUND" -> "转账单/红包不存在或已被删除。"
            "NOT_CONFIGURED" -> "支付通道未配置（NOT_CONFIGURED），当前无法完成该资金操作。"
            "EXPIRED" -> "该转账/红包已过期，资金将按服务端规则退回。"
            "MEMBERSHIP_UNAVAILABLE" -> "群成员校验暂不可用（MEMBERSHIP_UNAVAILABLE），请稍后重试。"
            "UNAUTHORIZED" -> "登录已过期，请重新登录后再试。"
            "PROVIDER_TIMEOUT" -> "支付通道超时，请稍后重试；幂等键已复用，不会重复扣款。"
            "PROVIDER_UNAVAILABLE" -> "支付通道暂不可用，请稍后重试。"
            "RATE_LIMITED" -> "操作过于频繁，请稍后再试。"
            else -> "操作失败（${e.code}）：${e.message ?: "服务端拒绝"}"
        }
        is CoreFailure.Offline -> "网络不可用，请检查连接后重试（幂等键已复用，不会重复扣款）。"
        is CoreFailure.Unauthorized -> "登录已过期，请重新登录。"
        is CoreFailure.Permission -> "没有权限执行该操作。"
        else -> e.message?.takeIf { it.isNotBlank() } ?: "操作失败，请稍后重试。"
    }

    /**
     * 从直聊会话 id `d-<a>~<b>` 反解对方 user_id。
     * 群聊（非 `d-` 前缀或两段以上）返回 null——服务端转账是收付双方点对点，
     * 群聊转账不在本期范围，UI 应明确提示而非猜一个收款人。
     */
    fun peerUserIdFromConv(conv: String?, myId: String?): String? {
        val c = conv ?: return null
        if (!c.startsWith("d-")) return null
        val body = c.removePrefix("d-")
        val parts = body.split("~")
        if (parts.size != 2) return null
        return parts.firstOrNull { it.isNotBlank() && it != myId }
    }

    /** 生成客户端幂等键（转账 create 重试复用；红包 create 由 FFI 内部生成）。 */
    fun newIdempotencyKey(prefix: String): String =
        "$prefix-${System.currentTimeMillis()}-${(0..999999).random()}"
}
