package com.wxlike.mobile.ui.v2.data.outbox

import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.ui.v2.domain.outbox.OutboxFlushReport
import com.wxlike.mobile.ui.v2.domain.outbox.OutboxRepository
import com.wxlike.mobile.ui.v2.domain.outbox.OutboxSummary

/**
 * 发件箱域仓库的 UI 层适配入口（A-2，照抄 A-1 ChatRepositoryAdapter）。
 *
 * 本类位于 `ui/v2/data/outbox`，**不 import uniffi**：它只把 domain 接口调用委托给
 * [CoreRepository] 的 outbox 投影方法（`outboxDomain*`），FFI ↔ domain 映射全部在 data 层
 * `com.wxlike.mobile.data.outbox.OutboxMappers` 完成。UI（ui/components/OutboxPanel）只依赖
 * [OutboxRepository] 接口与 `ui.v2.domain.outbox.*` 模型。
 *
 * 构造方式：OutboxPanel 仍保留 `OutboxPanel(repository: CoreRepository, ...)` 外部签名
 * （ui/conversations/ConversationListScreen 具名传参，C-3 并行代理在改，不能动调用方），
 * 组件内部用 `remember(repository) { OutboxRepositoryAdapter(repository) }` 派生 adapter。
 */
class OutboxRepositoryAdapter(
    private val core: CoreRepository,
) : OutboxRepository {

    override suspend fun status(): OutboxSummary = core.outboxDomainStatus()

    override suspend fun flush(): OutboxFlushReport = core.outboxDomainFlush()

    override suspend fun retry(taskId: String): OutboxSummary = core.outboxDomainRetry(taskId)

    override suspend fun drop(taskId: String): Boolean = core.outboxDomainDrop(taskId)

    override fun coreHandlePendingJobs(): Long = core.outboxDomainCoreHandlePendingJobs()
}
