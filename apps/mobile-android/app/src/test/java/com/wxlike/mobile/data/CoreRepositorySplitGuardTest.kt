package com.wxlike.mobile.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * CoreRepository 拆分结构守卫（issue #528 Batch C2，纯 JVM 源码文本断言，不依赖 Android/native）。
 *
 * 锁定：
 *  1. 回填环已消除：CoreRepository 不再声明 `sessionRefreshTrigger` 可变字段，AppContainer 不再
 *     构造后回填 setter，而是经 SessionExecutor 构造注入 SessionRefreshTrigger；
 *  2. 五个业务域委托 Repository 存在且单文件 ≤200 行；
 *  3. 14 个幂等读方法的 401 重试包裹点精确保留（写操作不重试）；
 *  4. 薄门面 CoreRepository 保留全部既有 public 方法签名，6 个 adapter / 约 20 个 UI 调用点零改动。
 */
class CoreRepositorySplitGuardTest {

    @Test
    fun backfillCycle_removed_andExecutorConstructorInjected() {
        val mainDir = locateMainJavaDir()
        val core = read(mainDir, "data/CoreRepository.kt")
        val container = read(mainDir, "di/AppContainer.kt")
        val executor = read(mainDir, "data/session/SessionExecutor.kt")

        // CoreRepository 不再持有构造后回填的可变触发器字段（KDoc 里的历史说明不含类型声明冒号）。
        assertFalse(
            "CoreRepository 不得再声明 sessionRefreshTrigger 可变字段",
            core.contains("sessionRefreshTrigger:"),
        )
        assertFalse(
            "CoreRepository 不得再内联读取回填触发器",
            core.contains("sessionRefreshTrigger?.refreshSessionAfterUnauthorized"),
        )
        // 门面构造函数直接接收 SessionExecutor。
        assertTrue("CoreRepository 构造函数必须注入 SessionExecutor", core.contains("sessionExecutor: SessionExecutor"))
        assertTrue("CoreRepository 必须构造五个域委托", core.contains("ChatRepository(wxlike, sessionExecutor)"))
        assertTrue("CoreRepository 必须构造 ContactsRepository", core.contains("ContactsRepository(wxlike, sessionExecutor)"))
        assertTrue("CoreRepository 必须构造 MediaRepository", core.contains("MediaRepository(wxlike, appContext, sessionExecutor)"))
        assertTrue("CoreRepository 必须构造 WalletRepository", core.contains("WalletRepository(wxlike, sessionExecutor)"))
        assertTrue("CoreRepository 必须构造 AccountRepository", core.contains("AccountRepository(wxlike, config, sessionExecutor)"))

        // AppContainer 不再回填，改为构造 SessionExecutor 并传入。
        assertFalse(
            "AppContainer 不得再构造后回填 sessionRefreshTrigger",
            container.contains("sessionRefreshTrigger"),
        )
        assertTrue("AppContainer 必须 import SessionExecutor", container.contains("import com.wxlike.mobile.data.session.SessionExecutor"))
        assertTrue(
            "AppContainer 必须以构造注入方式创建 SessionExecutor(this@AppContainer)",
            container.contains("SessionExecutor(this@AppContainer)"),
        )

        // SessionExecutor 构造函数直接注入端口。
        assertTrue("SessionExecutor 必须构造注入 SessionRefreshTrigger", executor.contains("refreshTrigger: SessionRefreshTrigger"))
        assertTrue("SessionExecutor 必须复用 SessionRequestRetry", executor.contains("SessionRequestRetry("))
    }

    @Test
    fun fiveDomainRepositories_exist_andEachAtMost200Lines() {
        val mainDir = locateMainJavaDir()
        val domains = listOf(
            "data/chat/ChatRepository.kt",
            "data/contact/ContactsRepository.kt",
            "data/media/MediaRepository.kt",
            "data/money/WalletRepository.kt",
            "data/account/AccountRepository.kt",
        )
        domains.forEach { relative ->
            val file = File(mainDir, "com/wxlike/mobile/$relative")
            assertTrue("缺少域委托文件：$relative", file.exists())
            val lines = file.readLines().size
            assertTrue("$relative 必须 ≤200 行（实际 $lines）", lines <= 200)
        }
    }

    @Test
    fun eighteenIdempotentReadRetryWrappers_preservedAcrossAllFiveDomains() {
        val mainDir = locateMainJavaDir()
        val delegateFiles = listOf(
            "data/chat/ChatRepository.kt",
            "data/contact/ContactsRepository.kt",
            "data/media/MediaRepository.kt",
            "data/money/WalletRepository.kt",
            "data/account/AccountRepository.kt",
        )
        var wrapCount = 0
        delegateFiles.forEach { relative ->
            val text = read(mainDir, relative)
            val count = Regex("sessionExecutor\\.withSessionRetry\\s*\\{").findAll(text).count()
            assertTrue(
                "$relative 必须注入 SessionExecutor 并至少包裹 1 个幂等读方法（实际 $count）",
                text.contains("sessionExecutor: SessionExecutor") && count >= 1,
            )
            wrapCount += count
        }
        assertEquals(
            "18 个幂等读方法（chat 4 + contacts 4 + media 2 + wallet 4 + account 4）必须保留 401 重试包裹",
            18,
            wrapCount,
        )
    }

    @Test
    fun facade_preservesAllPublicMethodSignatures() {
        val mainDir = locateMainJavaDir()
        val core = read(mainDir, "data/CoreRepository.kt")
        val preserved = listOf(
            "suspend fun conversations(",
            "suspend fun history(",
            "suspend fun markRead(",
            "suspend fun unread(",
            "suspend fun sendText(",
            "suspend fun sendImage(",
            "suspend fun sendVoiceFile(",
            "suspend fun sendTextReply(",
            "suspend fun forwardMessage(",
            "suspend fun recallMessage(",
            "suspend fun favoriteMessage(",
            "suspend fun searchMessages(",
            "suspend fun mediaUploadProgress(",
            "suspend fun outboxStatus(",
            "suspend fun flushOutbox(",
            "suspend fun retryOutbox(",
            "suspend fun dropOutbox(",
            "suspend fun mediaBlob(",
            "suspend fun voiceMediaBytes(",
            "suspend fun chatConversations(",
            "suspend fun chatHistory(",
            "suspend fun chatSendText(",
            "suspend fun chatSendImage(",
            "suspend fun chatFavoriteMessage(",
            "suspend fun chatSearchMessages(",
            "suspend fun chatRetryOutbox(",
            "suspend fun chatMediaBytes(",
            "fun directConvId(",
            "suspend fun friends(",
            "suspend fun friendRequestsIncoming(",
            "suspend fun friendRequestsOutgoing(",
            "suspend fun createFriendRequest(",
            "suspend fun acceptFriendRequest(",
            "suspend fun declineFriendRequest(",
            "suspend fun profile(",
            "suspend fun me(",
            "suspend fun meProfile(",
            "suspend fun contactFriends(",
            "suspend fun contactFriendRequests(",
            "suspend fun contactGroupConversations(",
            "suspend fun contactProfile(",
            "suspend fun contactFriendsWithProfiles(",
            "suspend fun contactIncomingRequestsWithProfiles(",
            "suspend fun contactOutgoingRequestsWithProfiles(",
            "suspend fun updateProfile(",
            "suspend fun connect(",
            "suspend fun disconnect(",
            "suspend fun liveInfo(",
            "suspend fun session(",
            "suspend fun login(",
            "suspend fun register(",
            "suspend fun logout(",
            "suspend fun loginSmsChallenge(",
            "suspend fun loginSmsVerify(",
            "suspend fun qrCreate(",
            "suspend fun qrPoll(",
            "suspend fun qrExchange(",
            "suspend fun walletBalance(",
            "suspend fun transferPrepare(",
            "suspend fun transferCreate(",
            "suspend fun redPacketCreate(",
            "suspend fun moneySession(",
            "suspend fun moneyFriends(",
            "suspend fun moneyProfile(",
            "suspend fun moneyWalletBalance(",
            "suspend fun moneyTransferCreate(",
            "suspend fun moneyRedPacketCreate(",
            "fun mapLiveState(",
            "suspend fun meDomainProfile(",
            "suspend fun meUpdateProfile(",
            "suspend fun outboxDomainStatus(",
            "suspend fun outboxDomainFlush(",
            "suspend fun outboxDomainRetry(",
            "suspend fun outboxDomainDrop(",
            "val liveState",
        )
        val missing = preserved.filterNot { core.contains(it) }
        assertTrue("薄门面必须保留全部既有 public 签名，缺失：$missing", missing.isEmpty())
    }

    private fun read(mainDir: File, relative: String): String {
        val file = File(mainDir, "com/wxlike/mobile/$relative")
        if (!file.exists()) error("缺少生产文件：$relative（$mainDir）")
        return file.readText()
    }

    private fun locateMainJavaDir(): File {
        var dir: File = File(System.getProperty("user.dir") ?: ".")
        repeat(8) {
            val candidate = File(dir, "src/main/java")
            if (candidate.isDirectory) return candidate
            dir = dir.parentFile ?: return@repeat
        }
        error("找不到 src/main/java（user.dir=${System.getProperty("user.dir")}）")
    }
}
