# 桌面桥 `messaging.send` 幂等：本地三层 + 服务端按 key 去重的边界说明

适用范围：`ui/src-tauri`（Rust 桌面桥，`core_bridge`）的 `messaging.send` action，
以及服务端 `POST /api/conv/{conv_id}/send` 的幂等契约。
前端负责生成 `idempotency_key`（优先）/ `client_msg_id`；Rust 侧既做**本机本地去重**
（内存 + 落盘跨进程），也在 text/image 分支把 `idempotency_key` 透传给服务端做
**服务端真去重**。本文档不改变前端契约。

> 一句话结论（2026-12 核实，取代旧版"服务端不保证"的说法）：
>
> 1. **本机本地层**：同一台机器、同一个应用数据目录、同一个 `(conv_id, token)`
>    的发送，在进程内并发、进程重启、同机多进程三种情况下都只真正发送一次并返回
>    首次结果（见第 1–3 节）。
> 2. **服务端层（已实现并测试）**：`POST /api/conv/{conv_id}/send` 按
>    **`(user_id, conv_id, idempotency_key)`** 派生稳定 `msg_id` 去重——同键同参
>    重放返回同一 `msg_id`、只落一条、不重复扇出；同键异参返回 **409**
>    `idempotency key reused with different parameters`，不静默覆盖（见第 4 节）。
> 3. **仍未覆盖**：跨设备 / 多端（各端 key 是本地随机 token，互不相同）、换 key
>    重发、超过本地 TTL/CAP 后前端重新生成 key、以及仍走 QUIC 的 file/voice/sticker
>    与无 key 发送（见第 6 节）。**不得声称"端到端跨设备幂等已解决"。**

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
重启后本地没有 record，同 key 重发会再次进入发送流程。对**带 key 的 text/image
HTTP 发送**，服务端按 `(user, conv, key)` 去重（见第 4 节），重放会命中同一条消息、
返回同一 `msg_id`，不会产生第二条；但对仍走 QUIC 的分支（file/voice/sticker、无 key
发送、以及 HTTP 传输失败后回退 QUIC 的窄窗口），服务端只按 envelope `msg_id` 去重，
新发送是随机 `msg_id`，崩溃后重发可能成为第二条（见第 6 节）。客户端无法在"结果
未知"时安全地判定已发送，本地层与服务端层各自兜底。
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

## 4. 服务端幂等：已核实的 HTTP 契约（`POST /api/conv/{conv_id}/send`）

> 本节为 2026-12 读码核实结论，取代旧版"服务端自身幂等不保证"的过期表述。
> 服务端**已经**按幂等键真去重，且有集成测试（见第 7 节）。

### 4.1 去重维度与 msg_id 派生

- 路由：`server/src/history/mod.rs:73`（`.route("/api/conv/{conv_id}/send", post(send_message))`），
  handler `server/src/history/handlers.rs:185`。
- 键来源：**JSON body 字段** `idempotency_key`（`server/src/history/model.rs:124`，
  `SendBody.idempotency_key: Option<String>`）。服务端**不读** `Idempotency-Key`
  请求头；桌面桥因此把键放在 body（见 4.3）。
- 派生：`msg_id = SHA256(key || user_id || conv_id)` 的前 16 字节
  （`server/src/history/model.rs:156-166` `idempotent_msg_id`），在 handler 中
  应用于 `server/src/history/handlers.rs:263-264`。
- **精确去重维度是 `(user_id, conv_id, idempotency_key)`**：`user` 与 `conv` 都参与
  哈希，因此同一 key 换到别的会话、或由别的用户发送，会派生出不同 `msg_id`，不会
  跨会话/跨用户误合并。服务端**没有独立的 key 表**：去重靠"确定性 `msg_id` 主键 +
  重放字段比对"实现。

### 4.2 重放与冲突语义

- **同键同参重放**：提交 hub 前先做 `http_send_replay`
  （`server/src/history/handlers.rs:144-163`，调用点 `handlers.rs:265-267`）。
  若该 `msg_id` 已存在且 `conv_id/sender/to/body/quote_of` 等可比字段一致，直接返回
  原 `msg_id`（200），**不再次 `hub.submit`**，因此不重复落库、不重复扇出/镜像/通知。
- **同键异参**：派生 `msg_id` 相同但内容（正文 / 引用 / 收件人等）不一致时，返回
  **409** 与稳定文案 `idempotency key reused with different parameters`
  （`server/src/history/handlers.rs:159`），**不静默覆盖**原消息；hub 提交后若仍撞
  `QuoteReplayConflict`，有同样的兜底（`handlers.rs:274-278`）。
- **不同 key**：派生出不同 `msg_id`，正常产生第二条（防止过度去重）。
- 转发发送 `POST /api/conv/{conv_id}/forward` 复用同一套派生与重放
  （`server/src/history/handlers.rs:346`、`402`、`439`）。

### 4.3 桌面桥如何把键传给服务端（本轮补齐）

旧实现里 `message_send` 只用 `idempotency_key` 做**本地**缓存 token
（`ui/src-tauri/src/core_bridge/messaging.inc:645-651`），`message_send_once` 并未把键
发到网络——桌面发送实际走 QUIC `client.send(&env)`（`ui/src-tauri/src/app_state/mod.rs`
的 `send_body_with_echo_status`），而 QUIC `Envelope` 每次新发送生成随机 `msg_id`
（`crates/core/src/types.rs:135`、`185`），不带请求级 key。

本轮在 Rust 侧补齐 **text/image 的 HTTP 幂等发送**：

1. `message_send` 把 `idempotency_key` 透传给 `message_send_once`
   （`messaging.inc:661`、`678`、`685`）→ `send_body_by_kind`（`messaging.inc:731`）。
2. 纯函数 `messaging_send_wire_body`（`messaging.inc:700-723`）构造服务端 `SendBody`
   JSON：`kind` / `text` 或 `media_id` / `idempotency_key`；无键或空白键不插入该字段，
   绝不替调用方编键；file/voice/sticker 返回 `None`。
3. text/image 带键时调用 `AppState::send_message_http`
   （`ui/src-tauri/src/app_state/messaging_http.rs:23`，由 `app_state/mod.rs`
   `mod messaging_http;` 挂载，与 `messaging.rs` 同属一个 `impl AppState`），
   `POST /api/conv/{conv}/send`，键在 body；成功后按返回的服务端 `msg_id` 写本地回显。
4. **三态返回**：`Ok(Some(reply))` 服务端 2xx（含同键重放）；`Ok(None)` 传输层失败
   （连不上/超时）→ 回退既有 QUIC 路径保投递；`Err(msg)` 服务端明确拒绝（4xx/5xx，
   含同键异参 409）→ 直接报错，**不回退 QUIC**，以免绕过服务端幂等把冲突变成第二条。
5. 无键的 text/image，以及 file/voice/sticker，保持原有 QUIC 行为不变。

> 注意：QUIC hub 层另有一套按 envelope `msg_id` 的重放去重
> （`crates/net/src/mq_hub/guards.rs:70-78` `check_replay`），它服务于 outbox/QUIC
> 重试复用同一 envelope；它**不是**按请求级 `idempotency_key` 去重，不要与第 4.1 节
> 的 HTTP 键去重混为一谈。

## 5. 三层幂等层次表

| 层次 | 机制 | 覆盖什么 | 不覆盖什么 |
| --- | --- | --- | --- |
| **① 本地内存** | `SendDedupeCache` 并发合并 + `InFlight`/`Condvar`（`support_state.inc`） | 同进程并发同 key 只发一次、等待同一次结果（上限 120s） | 进程重启、跨进程、TTL 过期、CAP 淘汰后 |
| **② 本地落盘跨进程** | `send_dedupe.json` + OS 文件咨询锁 + 在途 marker 租约（`send_dedupe_store.inc`） | 重启后同 key 返回首次完整 JSON；同机同数据目录多进程互斥；崩溃 marker 租约接管 | 不同数据目录/不同系统用户/不同机器；TTL 10min、CAP 1024 之后；文件系统不支持咨询锁的极端挂载 |
| **③ 服务端按 key 去重** | HTTP `/send` 派生 `msg_id` + 重放字段比对（第 4 节） | 同 `(user, conv, key)` 重放只落一条、返回同一 `msg_id`、不重复扇出；同键异参 409；不同 key 正常两条 | 跨设备（各端 key 本地随机、不一致）；换 key/重新生成 key；未走 HTTP 的 QUIC 分支；HTTP 传输失败回退 QUIC 的窄窗口（见第 6 节） |

三层是**叠加兜底**关系：① 挡同进程并发，② 挡重启/同机多进程，③ 挡前两层都失效
（崩溃未落盘、TTL/CAP 过期、同机不同目录、网络重试）且请求确实带同一 key 到达服务端
的情况。③ 是唯一能跨进程/跨重启的服务端真相，但它只认 key 字符串，不做内容级去重。

## 6. 剩余真实风险（如实说明，不得声称已解决）

1. **跨设备 / 多端不合并**：`idempotency_key` 由前端每端生成（优先请求级 key，缺失时
   回退 `client_msg_id`），手机端、另一台电脑、Web 端各自有独立数据目录与本地随机
   token，**同一逻辑消息在多端重复发送时 key 不同，服务端无法合并**。要跨设备幂等，
   需前端使用跨端稳定的业务键（如会话内客户端生成的全局唯一 id 并在多端同步复用），
   当前未实现。
2. **换 key / 重新生成 key**：本地 TTL（10 分钟）或 CAP（1024 条）淘汰后，若前端重新
   生成 key 而非复用原 key，服务端视为新消息；服务端只按 key 去重，不做正文内容去重。
3. **QUIC 分支未带请求级 key**：file/voice/sticker、无 key 的 text/image 仍走 QUIC；
   QUIC hub 仅按 envelope `msg_id` 去重，新发送是随机 `msg_id`，只有 outbox/QUIC
   重试复用同一 envelope 才命中。
4. **HTTP 传输失败回退 QUIC 的窄窗口**：若 HTTP POST 已在服务端提交但响应丢失
   （传输层报错 → `Ok(None)`），桥会回退 QUIC 重发，而 QUIC 用新随机 `msg_id` 且不带
   key，理论上可能产生第二条；TTL 内的 UI 重试仍被本地层挡住，但这条内部回退不经过
   本地缓存。彻底消除需让 QUIC 路径也携带并消费同一 key（协议层改造，本轮未做）。
5. **同机不同数据目录 / 不同系统用户**：本地锁与 `send_dedupe.json` 不共享，② 失效；
   此时仅当两端使用**相同 key** 时服务端 ③ 才能兜底，key 不同则不能。
6. **服务端维度限定在同一会话同一用户**：`(user, conv, key)` 中 `user`/`conv` 都参与
   哈希，同一 key 跨会话或跨用户不会冲突（这是防误合并的特性）；因此 key 复用时必须
   限定在同一会话、同一发送者。
7. **网络成功但响应丢失且本地未落盘**：TTL 内重试命中本地缓存；若崩溃/落盘失败导致
   本地无 record，带 key 的 HTTP 重放由服务端 ③ 兜底，QUIC 分支则按第 3/4 条处理。

对外措辞应保持为："桌面客户端在本机/本数据目录内对同一幂等键做了持久化去重与并发
合并；带 key 的 text/image 发送由服务端按 `(user, conv, key)` 去重"，**不得表述为
"消息发送已端到端跨设备幂等 / 任何情况下服务端都不会重复"**。

## 7. 测试与隔离

### 7.1 桌面桥单测（`ui/src-tauri/src/core_bridge/tests.inc`，`cargo test --lib`）

本地去重相关（均使用临时目录）：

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

本轮新增（服务端透传）：

- `messaging_send_wire_body_carries_key_and_server_shape`（`tests.inc:686`）：text/image
  的 wire body 含 `kind`/正文或 `media_id`/`idempotency_key`；无键/空白键不插入该字段；
  file/voice 返回 `None` 走 QUIC。
- `send_message_http_posts_idempotency_key_in_body`（`tests.inc:713`）：起回环 HTTP
  server，验证 `AppState::send_message_http` 真的 `POST /api/conv/{conv}/send`、键在
  JSON body、带 `Authorization: Bearer` 头，并返回 `Some(reply)`。

既有 8 条进程内幂等单测（同 key 合并、不同 key 分离、错误重试、LOCAL_QUEUED 缓存、
无 key 直通、TTL 过期、CAP 淘汰、并发合并）保持不变、未改弱；
E2E `win_shell_e2e.rs::idempotent_resend_of_send_produces_exactly_one_message` 继续断言
重发不产生第二条且 `msg_id` 一致（该用例第二次调用被本地缓存拦截，不触达服务端）。

### 7.2 服务端集成测试（`server/tests/`，`cargo test -p wxlike-server`）

- `mailbox_mirror.rs:431` `http_send_reuses_the_hub_path_and_is_idempotent`：同 key 重放
  返回同一 `msg_id`、收件人未读=1、history 仅 1 条。
- `mailbox_mirror.rs:649` `http_idempotent_replay_fans_out_exactly_once`（本轮新增）：
  收件人 QUIC 在线时，同 key 重放后**实时帧不重复扇出**（补未读/history 之外的在线通知层）。
- `send_quote_of.rs:573` `same_key_with_different_quote_of_is_409`：同键换引用/换正文/
  去引用均 409，且断言稳定文案 `idempotency key reused with different parameters`
  （本轮补强文案断言），库里保持第一次那条；同参重放 200 且 `msg_id` 不变。
- `send_quote_of.rs:253` `send_without_quote_of_is_unchanged`：不同 key 产生不同
  `msg_id`、共 2 条（本轮补显式 `assert_ne!`，防过度去重）；同 key 重放不增行。
- `mailbox_mirror.rs:547` `http_forward_copies_into_the_target_conversation`：转发同键
  重放同样幂等（同 `msg_id`、未读=1）。

## 8. 维护指引

- 改 TTL / CAP / 等待上限：改 `support_state.inc` 的 `SEND_DEDUPE_TTL_MS` /
  `SEND_DEDUPE_CAP` / `SEND_DEDUPE_WAIT_TIMEOUT_MS`，store 层引用同一常量，勿另立数值。
- 改落盘格式：升 `SEND_DEDUPE_STORE_VERSION` 并在 `read_locked` 做迁移；旧文件损坏走
  `.json.corrupt` 备份 + 空表启动。
- 不要为锁引入第三方 crate；`std::fs::File::lock/try_lock` 已满足需求。
- 服务端键去重契约在 `server/src/history/handlers.rs`（`send_message` /
  `http_send_replay`）与 `server/src/history/model.rs`（`idempotent_msg_id`）；改派生
  算法或冲突文案必须同步改 `server/tests/` 与本文第 4、7 节。
- 桌面桥透传键的入口是 `messaging.inc::send_body_by_kind` →
  `AppState::send_message_http`；新增发送 kind 时，若服务端 `/send` 支持，应在
  `messaging_send_wire_body` 补上 body 形状，否则如实保留 QUIC 路径并在第 6 节登记。
- 对外承诺必须区分三层：本机本地去重（①②）、服务端 `(user,conv,key)` 去重（③）、
  跨设备/换 key/QUIC 分支（不保证，见第 6 节）；不得由客户端层替代服务端契约，也不得
  把 ③ 夸大成跨设备端到端幂等。
