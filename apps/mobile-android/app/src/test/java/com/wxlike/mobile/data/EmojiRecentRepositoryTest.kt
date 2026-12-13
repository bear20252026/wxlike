package com.wxlike.mobile.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.io.File
import java.util.Properties

/**
 * 最近使用持久化测试（纯 JVM，不依赖 Android SharedPreferences）。
 *
 * 生产侧 [BuiltInEmoji.recent]/[BuiltInEmoji.recordRecent] 使用 SharedPreferences
 * （`wxlike_builtin_emoji` / `recent_entries`，MODE_PRIVATE）；本测试用**真实文件**
 * 实现同一个 [KeyValueStore] 接口，模拟“进程重启后新仓库实例读同一存储”，
 * 证明：跨进程/重启仍存在、≤24 条、最近优先、同表情不重复堆积。
 */
class EmojiRecentRepositoryTest {

    private lateinit var storeFile: File

    @Before
    fun setUp() {
        storeFile = File.createTempFile("wxlike-emoji-recent-", ".properties")
        storeFile.deleteOnExit()
    }

    /** 真实文件键值存储：每次 put 落盘，新实例构造时从文件重读（模拟进程重启）。 */
    private class FileKeyValueStore(private val file: File) : KeyValueStore {
        private val props = Properties().apply {
            if (file.exists()) file.inputStream().use { load(it) }
        }

        override fun getString(key: String, default: String): String =
            props.getProperty(key) ?: default

        override fun putString(key: String, value: String) {
            props.setProperty(key, value)
            file.outputStream().use { props.store(it, "wxlike emoji recent test") }
        }
    }

    private fun newRepository(): EmojiRecentRepository =
        EmojiRecentRepository(FileKeyValueStore(storeFile))

    @Test
    fun sequentialPicks_keepAtMost24_mostRecentFirst() {
        val repo = newRepository()
        // 模拟面板逐次点选 25 个表情（每次 record 一个，最新在前）。
        for (i in 1..25) {
            repo.record(listOf("emoji_builtin_%03d".format(i)))
        }

        val recent = repo.loadEntries()
        assertEquals(24, recent.size)                 // ≤24 条
        assertEquals("emoji_builtin_025", recent.first()) // 最近优先
        assertEquals("emoji_builtin_002", recent.last())  // 最早的 001 被挤出
        assertFalse(recent.contains("emoji_builtin_001"))
    }

    @Test
    fun restart_newRepositoryInstance_readsSameFile_persistsAcrossProcessRestart() {
        val repo1 = newRepository()
        repo1.record(listOf("emoji_builtin_001"))
        repo1.record(listOf("emoji_builtin_002"))
        repo1.record(listOf("emoji_builtin_003"))

        // 模拟进程重启：全新仓库 + 全新存储实例，指向同一个持久化文件。
        val repo2 = newRepository()
        val recent = repo2.loadEntries()

        assertEquals(listOf("emoji_builtin_003", "emoji_builtin_002", "emoji_builtin_001"), recent)
        // 文件确实落盘（不是内存 Map）。
        assertTrue(storeFile.exists() && storeFile.length() > 0)
    }

    @Test
    fun rePickExistingEmoji_movesToFront_withoutDuplicate() {
        val repo = newRepository()
        repo.record(listOf("emoji_builtin_001"))
        repo.record(listOf("emoji_builtin_002"))
        repo.record(listOf("emoji_builtin_003"))

        // 再次点选 002：去重并置顶，不产生第二条。
        val after = repo.record(listOf("emoji_builtin_002"))

        assertEquals(3, after.size)
        assertEquals("emoji_builtin_002", after.first())
        assertEquals(1, after.count { it == "emoji_builtin_002" })
        assertEquals(listOf("emoji_builtin_002", "emoji_builtin_003", "emoji_builtin_001"), after)
    }

    @Test
    fun batchRecord_dedupesWithinOneCall_andLimitsTo24() {
        val repo = newRepository()
        // 一次点选多个（面板批量回调），含重复项与 26 个不同项。
        val batch = (1..26).map { "emoji_builtin_%03d".format(it) } +
            listOf("emoji_builtin_001", "emoji_builtin_002")
        val recent = repo.record(batch)

        assertEquals(24, recent.size)
        assertEquals(24, recent.distinct().size) // 同表情不重复堆积
        assertEquals("emoji_builtin_001", recent.first()) // 本次传入顺序即最新顺序
    }

    @Test
    fun emptyRecord_doesNotOverwriteExisting() {
        val repo = newRepository()
        repo.record(listOf("emoji_builtin_001"))
        val after = repo.record(emptyList())
        assertEquals(listOf("emoji_builtin_001"), after)
    }
}
