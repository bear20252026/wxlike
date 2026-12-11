package com.wxlike.mobile.ui.v2.pages

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * ChatsPage 真实仓库三态判定的 JVM 单元测试。
 *
 * 为什么选「纯逻辑 JUnit 单测」而不是 Compose UI / Robolectric 测试：
 * 1. apps/mobile-android 原本没有 src/test、src/androidTest，app/build.gradle.kts 也未声明
 *    junit / androidx.compose.ui:ui-test-junit4 / robolectric；本任务按约束冻结 build.gradle.kts
 *    （用户正在改），无法新增测试依赖，因此 Compose 仪器测试在本机无法落地。
 * 2. CoreRepository 是 final 具体类，构造依赖 WxlikeCore / FFI，无法在 JVM 单测里 fake，
 *    所以「点击重试按钮 → LaunchedEffect 重新发起 conversations()」这类 Compose 运行时交互
 *    无法在纯 JVM 测试中自动化；该链路通过编译 + 代码审查保证（LaunchedEffect(repo, refreshKey)，
 *    重试只做 refreshKey += 1，key 变化即重跑）。
 * 3. 把「空列表 / 失败 / 切 Tab 重建首帧 / demo 分支」的判定抽成无 Android、无 Compose 依赖的
 *    纯函数 [resolveChatsUiState] 与 [normalizeChatsErrorMessage]，即可用最小 JUnit 覆盖硬验收口径。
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

    /** 真实 repo 返回空列表 → Empty，且绝不回退 demo / 不进入 Ready。 */
    @Test
    fun realRepo_emptyList_showsEmpty_andNeverFallsBackToDemo() {
        val state = resolveChatsUiState(repoAvailable = true, items = emptyList(), error = null)

        assertEquals(ChatsUiState.Empty, state)
        assertFalse("真实 repo 空列表不得进入 Demo", state is ChatsUiState.Demo)
        assertFalse("真实 repo 空列表不得进入 Ready", state is ChatsUiState.Ready)
    }

    /** 真实 repo 请求失败 → Failed，且保留服务端/异常真实 message。 */
    @Test
    fun realRepo_failure_showsFailedWithRealMessage() {
        val state = resolveChatsUiState(
            repoAvailable = true,
            items = null,
            error = "HTTP 500: internal error",
        )

        assertTrue(state is ChatsUiState.Failed)
        assertEquals("HTTP 500: internal error", (state as ChatsUiState.Failed).message)
    }

    /** 异常 message 为空白时回退 toString，保证错误原因不被吞成空串。 */
    @Test
    fun realRepo_failure_blankThrowableMessage_usesToString() {
        val thrown = RuntimeException("   ")
        val message = normalizeChatsErrorMessage(thrown)

        assertEquals(thrown.toString(), message)
        assertTrue(message.contains("RuntimeException"))
    }

    /** 异常有非空白 message 时原样保留（服务端 message 优先）。 */
    @Test
    fun realRepo_failure_nonBlankThrowableMessage_isPreserved() {
        val message = normalizeChatsErrorMessage(IllegalStateException("服务端拒绝"))

        assertEquals("服务端拒绝", message)
    }

    /**
     * 切 Tab 回来页面重建：remember 归零，realItems=null、realError=null。
     * 此时必须是 Loading（至少处于 loading/empty/列表之一），不能白屏，也不能闪回 demo。
     */
    @Test
    fun realRepo_initialLoad_afterTabRecreate_isLoading_notBlankOrDemo() {
        val state = resolveChatsUiState(repoAvailable = true, items = null, error = null)

        assertEquals(ChatsUiState.Loading, state)
        assertFalse("重建首帧不得回退 Demo", state is ChatsUiState.Demo)
        assertFalse("重建首帧不得直接 Empty", state is ChatsUiState.Empty)
    }

    /** 只有 repo == null（纯演示环境）才允许 Demo；演示环境即使带 error 也不显示假错误。 */
    @Test
    fun repoNull_returnsDemo_andIgnoresAnyError() {
        assertEquals(
            ChatsUiState.Demo,
            resolveChatsUiState(repoAvailable = false, items = null, error = "ignored"),
        )
        assertEquals(
            ChatsUiState.Demo,
            resolveChatsUiState(repoAvailable = false, items = emptyList(), error = null),
        )
    }

    /** 真实 repo 成功且非空 → Ready，携带真实会话条目。 */
    @Test
    fun realRepo_success_nonEmpty_isReadyWithItems() {
        val items = listOf(chatItem("a"), chatItem("b"))
        val state = resolveChatsUiState(repoAvailable = true, items = items, error = null)

        assertTrue(state is ChatsUiState.Ready)
        assertEquals(items, (state as ChatsUiState.Ready).items)
    }

    /**
     * 重试状态序列（复刻 LaunchedEffect(repo, refreshKey) 重跑时的状态变化）：
     * 1) 首载失败 → Failed；
     * 2) 点「重试」refreshKey+1，effect 重跑开头 realError=null、realItems 仍为 null → Loading；
     * 3) 重发请求成功且 0 条 → Empty（有数据则 Ready）。
     * 真正的「再次发起请求」由 refreshKey 变化触发 LaunchedEffect 重启保证（见 ChatsPage 实现）。
     */
    @Test
    fun retry_afterFailure_restartsLoadingThenRefetches() {
        val failed = resolveChatsUiState(repoAvailable = true, items = null, error = "network down")
        assertTrue(failed is ChatsUiState.Failed)

        // effect 重跑开头：realError 被清空，realItems 尚未返回 → Loading。
        val retryStart = resolveChatsUiState(repoAvailable = true, items = null, error = null)
        assertEquals(ChatsUiState.Loading, retryStart)

        // 重发请求成功、0 条 → Empty（不回退 demo）。
        val refetchEmpty = resolveChatsUiState(repoAvailable = true, items = emptyList(), error = null)
        assertEquals(ChatsUiState.Empty, refetchEmpty)

        // 重发请求成功、有数据 → Ready。
        val refetchReady = resolveChatsUiState(
            repoAvailable = true,
            items = listOf(chatItem("x")),
            error = null,
        )
        assertTrue(refetchReady is ChatsUiState.Ready)
    }
}
