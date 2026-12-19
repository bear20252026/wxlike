package com.wxlike.mobile.data.favorites

import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * [AndroidHttpFavoritesGateway.encodePathSegment] 纯 JVM 单测（不触网）。
 * 锁定 RFC 3986 路径段编码：action 名中的点保留，空格/分隔符/中文正确转义。
 */
class AndroidHttpFavoritesGatewayTest {

    private val gateway = AndroidHttpFavoritesGateway(
        baseUrlProvider = { "https://api.example" },
        ioDispatcher = Dispatchers.Unconfined,
    )

    @Test
    fun encodePathSegment_rfc3986() {
        // action 名中的点属于 unreserved，原样保留。
        assertEquals("favorite.list", gateway.encodePathSegment("favorite.list"))
        // 空格为 %20 而非 +。
        assertEquals("favorite%20search", gateway.encodePathSegment("favorite search"))
        // 路径/查询/片段分隔符转义。
        assertEquals("%2F%3F%23", gateway.encodePathSegment("/?#"))
        // 中文按 UTF-8 字节编码（“收藏” = E6 94 B6 E8 97 CF）。
        assertEquals("%E6%94%B6%E8%97%8F", gateway.encodePathSegment("收藏"))
    }
}
