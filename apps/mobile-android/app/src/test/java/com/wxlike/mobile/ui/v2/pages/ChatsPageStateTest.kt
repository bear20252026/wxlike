package com.wxlike.mobile.ui.v2.pages

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * ChatsPage 真实仓库三态判定的 JVM 单元测试。
 *
 * 硬约束：仓库不可用（repo == null）由 Composable 渲染「核心未就绪」，
 * [resolveChatsUiState] 只处理真实请求结果，**不存在 Demo 分支**。
 *
 * 运行前提（需在 app/build.gradle.kts 的 dependencies 补一行，本任务按约束未改该文件）：
 * ```
 * testImplementation("junit:junit:4.13.2")
 * ```
 * 然后在装有 JDK17 + Android SDK35 的机器上：
 * ```
 * cd apps/mobile-android
 * JAVA_HOME=/home/user/toolchains/jdk17 \
 * ANDROID_HOME=/home/user/toolchains/android-sdk \
 * /home/user/toolchains/gradle-8.11.1/bin/gradle :app:testDebugUnitTest
 * ```
 */
class ChatsPageStateTest {

    private fun chatItem(id: String = "c1"): ChatItem = ChatItem(
        id = id,
        title = "会话$id",
        preview = "preview",
        time = "",
        unread = 0,
        pinned = false,
        muted = false,
        isGroup = false,
        members = 0,
    )

    /** 真实 repo 返回空列表 → Empty，绝不进入 Ready。 */
    @Test
    fun emptyList_showsEmpty_andNeverReady() {
        val state = resolveChatsUiState(items = emptyList(), error = null)

        assertEquals(ChatsUiState.Empty, state)
        assertFalse("空列表不得进入 Ready", state is ChatsUiState.Ready)
    }

    /** 请求失败 → Failed，且保留服务端/异常真实 message。 */
    @Test
    fun failure_showsFailedWithRealMessage() {
        val state = resolveChatsUiState(
            items = null,
            error = "HTTP 500: internal error",
        )

        assertTrue(state is ChatsUiState.Failed)
        assertEquals("HTTP 500: internal error", (state as ChatsUiState.Failed).message)
    }

    /** 异常 message 为空白时回退 toString，保证错误原因不被吞成空串。 */
    @Test
    fun failure_blankThrowableMessage_usesToString() {
        val thrown = RuntimeException("   ")
        val message = normalizeChatsErrorMessage(thrown)

        assertEquals(thrown.toString(), message)
        assertTrue(message.contains("RuntimeException"))
    }

    /** 异常有非空白 message 时原样保留（服务端 message 优先）。 */
    @Test
    fun failure_nonBlankThrowableMessage_isPreserved() {
        val message = normalizeChatsErrorMessage(IllegalStateException("服务端拒绝"))

        assertEquals("服务端拒绝", message)
    }

    /**
     * 切 Tab 回来页面重建：remember 归零，items=null、error=null。
     * 此时必须是 Loading，不能白屏。
     */
    @Test
    fun initialLoad_afterTabRecreate_isLoading_notBlank() {
        val state = resolveChatsUiState(items = null, error = null)

        assertEquals(ChatsUiState.Loading, state)
        assertFalse("重建首帧不得直接 Empty", state is ChatsUiState.Empty)
    }

    /** 成功且非空 → Ready，携带真实会话条目。 */
    @Test
    fun success_nonEmpty_isReadyWithItems() {
        val items = listOf(chatItem("a"), chatItem("b"))
        val state = resolveChatsUiState(items = items, error = null)

        assertTrue(state is ChatsUiState.Ready)
        assertEquals(items, (state as ChatsUiState.Ready).items)
    }

    /**
     * 重试状态序列（复刻 LaunchedEffect(repo, refreshKey) 重跑时的状态变化）：
     * 1) 首载失败 → Failed；
     * 2) 点「重试」refreshKey+1，effect 重跑开头 error=null、items 仍为 null → Loading；
     * 3) 重发请求成功且 0 条 → Empty（有数据则 Ready）。
     */
    @Test
    fun retry_afterFailure_restartsLoadingThenRefetches() {
        val failed = resolveChatsUiState(items = null, error = "network down")
        assertTrue(failed is ChatsUiState.Failed)

        val retryStart = resolveChatsUiState(items = null, error = null)
        assertEquals(ChatsUiState.Loading, retryStart)

        val refetchEmpty = resolveChatsUiState(items = emptyList(), error = null)
        assertEquals(ChatsUiState.Empty, refetchEmpty)

        val refetchReady = resolveChatsUiState(
            items = listOf(chatItem("x")),
            error = null,
        )
        assertTrue(refetchReady is ChatsUiState.Ready)
    }
}
