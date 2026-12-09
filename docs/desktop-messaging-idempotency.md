# 桌面桥 `messaging.send` 客户端幂等：边界与实现说明

适用范围：`ui/src-tauri`（Rust 桌面桥，`core_bridge`）的 `messaging.send` action。
前端只负责生成 `idempotency_key`（优先）/ `client_msg_id`，去重逻辑全部在 Rust 侧，
本文档描述的是**客户端侧**幂等，不改变前端契约。

> 一句话结论：本实现保证"**同一台机器、同一个应用数据目录、同一个
> `(conv_id, token)`**"的发送在进程内并发、进程重启、同机多进程三种情况下都只
> 真正发送一次并返回首次结果；它**不保证服务端自身去重**，跨设备 / 不同 token /
> 不同数据目录的重复发送是否被服务端合并，由服务端实现决定。

## 1. 客户端侧解决了什么

去重键为 `(conv_id, token)`：`token` 优先取请求级 `idempotency_key`，缺失时回退
`client_msg_id`，两者皆空则不进缓存、保持"每次都发"的原行为
（见 `core_bridge/messaging.inc::message_send`）。

1. **同进程并发合并**：同 key 的并发调用只有第一个成为 Leader 真正执行发送，
   其余线程通过 `InFlight` 占位 + `Condvar` 等待同一次结果（等待上限 120s），
   不会各发一条（`support_state.inc::send_dedupe`）。
2. **进程重启后仍命中**：成功结果落盘，重启后同 key 重发直接返回第一次的完整
   JSON（含首次 `msg_id`），不二次发送、不二次 emit `message.created`。
3. **同机多进程互斥**：两个进程（或两个独立 store 实例）指向同一数据目录时，
   同一 key 只有一个成为发送者；另一个等待并读到同一条结果。跨进程协调使用
   `std::fs::File::lock/try_lock`（1.97 稳定）的 OS 咨询锁，**未引入第三方 crate**。
4. **TTL / CAP 语义保持不变**：TTL 仍为 10 分钟（`SEND_DEDUPE_TTL_MS`），
   容量仍为 1024 条（`SEND_DEDUPE_CAP`）；过期清理与 LRU 超容量淘汰都会落到磁盘，
   重启后过期条目不会再命中。
5. **失败不缓存、可重试**：`Err`（网络失败 / 校验失败等）与未知响应形状
   （`state` 不是 `SERVER_ACCEPTED` / `LOCAL_QUEUED`）一律 abort，不写盘、不占位，
   后续请求可重试；`LOCAL_QUEUED`（仅落本地 outbox、未真正发出）仍按成功态缓存，
   语义不被破坏。

## 2. 落盘格式、锁与崩溃一致性

实现：`ui/src-tauri/src/core_bridge/send_dedupe_store.inc`
（`SendDedupeStore`），内存快路径在 `support_state.inc` 的 `SendDedupeCache`。

### 2.1 文件位置

- 数据文件：`<数据目录>/send_dedupe.json`
- 锁文件：`<数据目录>/send_dedupe.write.lock`（独立文件，永不原子替换，锁绑定句柄/inode）

数据目录解析与 `messages.db` 同源（`support_session.inc`）：

1. 环境变量 `WXLIKE_DATA_DIR`（便携安装 / E2E 多账号隔离）；
2. 否则 Tauri `app.path().app_data_dir()`。

生产装配在 `lib.rs::run` 中调用 `core_bridge::install_send_dedupe_store(&app)`；
目录初始化或落盘失败时降级为纯进程内去重（eprintln 记账），**不阻断消息发送**。
单元测试一律使用 `std::env::temp_dir()` 下的临时目录（见 `tests.inc` 的
`TempDedupeDir`），不写用户真实数据目录。

### 2.2 JSON 格式

```json
{
  "version": 1,
  "records": [
    {
      "conv_id": "d-u1~u2",
      "token": "messaging.send:d-u1~u2:c1",
      "value": { "msg_id": "m-1", "state": "SERVER_ACCEPTED", "client_msg_id": "c1" },
      "state": "SERVER_ACCEPTED",
      "msg_id": "m-1",
      "at_ms": 1730000000000,
      "last_used_ms": 1730000000000
    }
  ],
  "markers": [
    { "conv_id": "d-u1~u2", "token": "...", "started_at_ms": 1730000000000, "pid": 12345 }
  ]
}
```

- `records`：只存成功态（`SERVER_ACCEPTED` / `LOCAL_QUEUED`），`value` 是首次返回
  给前端的完整 JSON，重发时原样返回；`state` / `msg_id` 为冗余审计字段。
- `markers`：跨进程"首个发送者在途"的租约占位，**不存结果**；发送结束
  （complete/abort）即删除。

### 2.3 锁与崩溃一致性

- **短事务锁**：每次读-改-写（claim / poll / complete / abort）先取
  `send_dedupe.write.lock` 的排他咨询锁；临界区内只做文件读写，**不跨网络发送**。
  不同 key 的发送不会互相长时间阻塞（仅在各自的短文件事务里串行）。
- **原子写**：写临时文件（同目录、带 pid）→ `sync_all` → `rename` 覆盖数据文件
  → best-effort fsync 目录。崩溃时数据文件要么是旧完整文件、要么是新完整文件，
  不会出现半截 JSON；JSON 损坏时旧文件备份为 `.json.corrupt` 并按空表启动。
- **锁释放**：锁守卫 `Drop` 时显式 `unlock`；即使进程崩溃 / 被 kill / 线程 panic，
  操作系统也会在 fd 关闭时自动释放咨询锁，**不会留下永久死锁**。
- **在途 marker 的崩溃接管**：若 Leader 在发送途中崩溃，marker 会残留；
  超过租约 `SEND_DEDUPE_MARKER_LEASE_MS`（120s，与同进程等待上限对齐）后，
  后来的进程可在 `claim` 时接管该 key 重新发送。租约期内其他进程等待 / 轮询。

### 2.4 已知崩溃窗口（诚实说明）

若发送请求**已到达服务端并被接受**，但进程在 `complete` 落盘之前崩溃（或落盘失败），
重启后本地没有 record，同 key 重发会再次进入发送流程。此时是否产生第二条消息取决于
**服务端自身的幂等能力**（见第 4 节）；客户端无法在"结果未知"时安全地判定已发送。
`LOCAL_QUEUED` 只落本地 outbox、不经过服务端，其结果在 complete 时落盘，崩溃窗口同理。

## 3. TTL 与 CAP 如何保持

- **TTL 10 分钟**：`claim` / `complete` 在写事务里按 `now - at_ms > 10min`
  清除过期 record 并回写磁盘；`poll` 只读判定、不回写。重启后过期条目在首次
  claim 时被清除，不会命中。内存表在 `send_dedupe_begin` 中按同一常量裁决。
- **CAP 1024 条**：`complete` 落盘前按 `last_used_ms` 升序淘汰最旧 record 直到
  不超过 1024；内存表在 `send_dedupe_complete` 中做同样的 LRU 淘汰（进行中占位不参与
  淘汰，避免误删在途发送）。磁盘与内存各自独立执行上限，均不超过 1024。
- 命中缓存会刷新内存 `last_used_ms`；磁盘 record 的 `last_used_ms` 在 claim 命中时
  一并刷新回写，保证跨重启 LRU 顺序尽量准确。

## 4. 没有解决什么（外部风险，不得声称"已解决服务端重复"）

本实现是**客户端侧**幂等，以下场景不在保证范围内：

1. **服务端自身幂等不可控**：如果两个不同客户端、不同 `idempotency_key` /
   `client_msg_id`，或同一客户端在缓存过期 / 被 CAP 淘汰 / marker 租约接管之后
   重复发送，服务端是否去重完全取决于服务端是否按幂等键去重。本桥不保证服务端
   只落一条消息。
2. **跨设备 / 多端**：手机端、另一台电脑、Web 端各自有独立数据目录与本地表，
   互不共享；同一消息在多端重复发送时，本实现无法合并。
3. **同一台机器但不同数据目录**：便携实例（`WXLIKE_DATA_DIR` 不同）、不同系统
   用户、或手动切换数据目录的两个进程不共享锁与记录，不构成跨进程互斥。
4. **TTL / CAP 窗口之外**：超过 10 分钟 TTL 或条目被 1024 容量淘汰后，同 key
   重发会被当作新发送；此时依赖服务端幂等。
5. **网络成功但响应丢失**：客户端在 TTL 内重试会命中本地缓存；若响应丢失且本地
   尚未完成落盘（崩溃 / 落盘失败），重发可能到达服务端，需服务端幂等兜底。
6. **单人多进程极端情况**：同机同目录的多进程已覆盖；但若两个进程使用不同数据
   目录、或锁文件所在文件系统不支持咨询锁（极少数网络盘 / 特殊挂载），跨进程互斥
   会退化为各自本地去重，需以服务端幂等为准。

因此对外措辞应保持为："桌面客户端在本机 / 本数据目录内对同一幂等键做了持久化
去重与并发合并"，**不得表述为"消息发送已端到端幂等 / 服务端不会重复"**。

## 5. 测试与隔离

`ui/src-tauri/src/core_bridge/tests.inc` 中新增（均使用临时目录）：

- `send_dedupe_persists_across_restart_same_key_returns_first_msg_id`：关闭 store 后同路径重开，
  同 key 只发一次且返回首次 `msg_id`，并校验磁盘字段。
- `send_dedupe_two_stores_same_key_only_one_send`：两个独立 store 实例（模拟两进程）
  并发同 key，只发送一次且双方拿到同一结果。
- `send_dedupe_os_lock_is_exclusive_across_instances`：锁文件互斥原语验证。
- `send_dedupe_fresh_marker_blocks_second_claim_until_complete`：新鲜 marker 阻塞第二实例，
  complete 后第二实例命中 Cached。
- `send_dedupe_expired_persisted_entry_allows_resend_after_restart`：重启后 TTL 过期可重发，
  旧记录被清除。
- `send_dedupe_persisted_cap_evicts_oldest_on_disk`：磁盘 CAP=1024，最旧条目被淘汰。
- `send_dedupe_persistent_concurrent_threads_merge`：持久化模式 8 线程同 key 合并。
- `send_dedupe_failure_and_unknown_shape_are_not_persisted`：Err 与未知形状不落盘，
  失败后重试成功并落盘。
- `send_dedupe_stale_marker_is_claimed_after_lease`：崩溃残留 marker 超过租约可被接管。

既有 8 条进程内幂等单测（同 key 合并、不同 key 分离、错误重试、LOCAL_QUEUED 缓存、
无 key 直通、TTL 过期、CAP 淘汰、并发合并）保持不变、未改弱；
E2E `win_shell_e2e.rs::idempotent_resend_of_send_produces_exactly_one_message` 继续断言
重发不产生第二条且 `msg_id` 一致。

## 6. 维护指引

- 改 TTL / CAP / 等待上限：改 `support_state.inc` 的 `SEND_DEDUPE_TTL_MS` /
  `SEND_DEDUPE_CAP` / `SEND_DEDUPE_WAIT_TIMEOUT_MS`，store 层引用同一常量，勿另立数值。
- 改落盘格式：升 `SEND_DEDUPE_STORE_VERSION` 并在 `read_locked` 做迁移；旧文件损坏走
  `.json.corrupt` 备份 + 空表启动。
- 不要为锁引入第三方 crate；`std::fs::File::lock/try_lock` 已满足需求。
- 任何"服务端幂等"相关的对外承诺都必须先确认服务端实现，不能由本客户端层替代。
