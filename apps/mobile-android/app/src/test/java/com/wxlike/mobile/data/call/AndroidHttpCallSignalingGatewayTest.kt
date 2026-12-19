package com.wxlike.mobile.data.call

import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * [AndroidHttpCallSignalingGateway.encodePathSegment] 纯 JVM 单测（不触网）。
 * 锁定 RFC 3986 路径段编码：空格必须是 %20（而非表单编码的 +），保留/分隔字符必须转义。
 */
class AndroidHttpCallSignalingGatewayTest {

    private val gateway = AndroidHttpCallSignalingGateway(
        baseUrlProvider = { "https://api.example" },
        ioDispatcher = Dispatchers.Unconfined,
    )

    @Test
    fun encodePathSegment_rfc3986_unreservedAndPercentEncoding() {
        // unreserved 字符原样保留。
        assertEquals("abcXYZ012-._~", gateway.encodePathSegment("abcXYZ012-._~"))
        // 空格必须编码为 %20，不能是 URLEncoder 表单编码的 +。
        assertEquals("a%20b", gateway.encodePathSegment("a b"))
        // 路径/查询/片段/表单分隔符必须转义，防止注入改变路由。
        assertEquals("%2F%3F%23%2B%2B%26%3D", gateway.encodePathSegment("/?#++&="))
        // 中文按 UTF-8 字节百分号编码（“汉” = E6 B1 89）。
        assertEquals("%E6%B1%89", gateway.encodePathSegment("汉"))
        // 空串保持空串。
        assertEquals("", gateway.encodePathSegment(""))
    }
}
