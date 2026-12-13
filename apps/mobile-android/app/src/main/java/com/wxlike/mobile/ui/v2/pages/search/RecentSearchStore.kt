package com.wxlike.mobile.ui.v2.pages.search

import android.content.Context

/**
 * 最近搜索本地持久化（SharedPreferences）。
 *
 * 选型理由（D12 不为架构加空抽象）：
 *  - 工程当前没有 DataStore 依赖，`data/ServerConfig.kt` 已使用 `MODE_PRIVATE` SharedPreferences；
 *  - 最近搜索是轻量、保序的字符串列表，用 [RecentSearchCodec] 以分隔符编码即可，不引入新依赖；
 *  - 仅本机存储，不涉及跨进程/复杂查询，SharedPreferences 足够。
 */
class RecentSearchStore(context: Context) {

    private val prefs = context.applicationContext
        .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    fun load(): List<String> =
        RecentSearchCodec.decode(prefs.getString(KEY_RECENT, null))

    fun save(queries: List<String>) {
        prefs.edit()
            .putString(KEY_RECENT, RecentSearchCodec.encode(queries))
            .apply()
    }

    fun clear() {
        prefs.edit().remove(KEY_RECENT).apply()
    }

    companion object {
        private const val PREFS_NAME = "wxlike_search_recent"
        private const val KEY_RECENT = "recent_queries"
    }
}
