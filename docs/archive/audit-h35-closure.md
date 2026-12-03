# H-35 收口：MQ 投递语义与背压

审计条目：`H-35 MQ 投递语义 / 背压`（默认生产）。**本条关闭。**

审计原文列了 7 处证据、1 组验收口径。下面逐条对照到实现与用例；四个子项各有
独立文档，本页只做索引与结论，不重复细节。

## 1. 逐条对照

| 审计证据 | 现状 | 落点 |
|---|---|---|
| 无 inflight/stored-ack 就标 delivered | v3 客户端 `StoredAck`：写进 socket 只是把离线行移进**有界 in-flight 窗口**，客户端 ack 游标才退休；断链把未确认的行放回队列；窗口溢出把最老的行回队而不是丢弃 | `mq_hub.rs::handle_stored_ack` / `record_inflight` / `release_inflight`；用例 `proto_v3::stored_ack_is_what_retires_a_parked_frame_not_the_write` |
| 一台设备成功就标整 user delivered | `DeliveryWrite { written, failed_devices, failed_unknown }`：**所有**在线设备写成功才算完成；失败设备各落一条专项行 | `mq_hub.rs::deliver_to` / `deliver_here`；`docs/archive/audit-h35-device-inbox.md` |
| remote MQ publish 成功等同 delivery | 跨 hub 帧走 `RoutedMsg`，目标 hub 真正写进连接/离线队列后才回 `DeliveryReceipt`；源 hub 收到回执才 `mark_delivered` | `mq_hub.rs::deliver_bytes` / `mark_content_delivered`；`docs/archive/audit-h35-remote-receipts.md` |
| 慢 client 无超时，拖垮 broadcast/consumption | 每连接写 2 s 上界（`DELIVER_WRITE_TIMEOUT_MS`），失败即 `abort()`；广播逐连接并发写，慢设备不拖死整轮 | `mq_hub.rs::write_frame_to` / `deliver_local`；`docs/archive/audit-h35-offline-budget.md` |
| 多步 frame 写超时留半帧 | `PeerConn::poisoned` + `abort()`：QUIC 走 `SendStream::reset(0)` 丢弃未读完字节，半帧不会和后续帧拼接 | `conn.rs`；`conn::tests::abort_poisons_the_connection_and_calls_the_carrier` |
| 离线队列无全局 row/byte/disk 预算 | `OfflineLimits`：全局 100,000 行 + 256 MiB，插入前检查，超限拒绝而不驱逐；SQLite 用 `DELETE ... RETURNING LENGTH(frame)` 同锁扣减 | `offline.rs`；`docs/archive/audit-h35-offline-budget.md` |
| MQ 总 backlog 无界（队列数随 hub 增长） | 全局 `BacklogBudget`：`publish` 前占额，额度耗尽直接拒绝形成背压；绝不 `MAXLEN` 裁 pending | `streams.rs`；`docs/archive/audit-h35-global-backlog.md` |

验收口径“per-device ack + offline enqueue + 有界 send timeout + 原子 frame 写；
全局队列预算与背压测试”逐项对应：

- **per-device ack**：离线行带 `device` 列，只由该 `device_id` claim；ack 是
  `(row id, claim_token)`，一台设备删不掉另一台的专项行；v3 的信箱游标也按
  `(user, device, conv)` 记录。
- **offline enqueue**：`deliver_here` 对失败设备/未知连接落 durable 行，重连
  `flush_parked` 按设备领取。
- **有界 send timeout / 原子 frame 写**：见上表第 4、5 行。
- **全局队列预算与背压测试**：离线侧 `OfflineLimits` 用例 + MQ 侧
  `BacklogBudget` 用例（含“额度耗尽时在碰 Redis 之前拒绝”）。

## 2. 语义决策：广播不进离线队列

服务端广播（空 `to`，走 `HubHandle::publish`）**只覆盖当前在线连接与各 hub
的队列**；离线成员不落队，权威状态依赖信箱/历史补拉。

理由：广播没有收件人列表，内容是瞬时通知；若给每个离线用户落队，成本是
`hub 数 × 离线用户数`，而它并不承载权威状态（群消息/会话消息走定向 fanout，
那条路径本来就落队）。这不是“还没做”，是把预期行为钉成用例：

- `offline_reconnect::a_broadcast_is_not_parked_for_offline_members`：广播后
  离线用户 `depth == 0`；同一 hub 上的定向帧 `depth == 1`（证明不是全局关掉了
  park，而是广播这条路本来就不落）。

## 3. 兼容与残留边界（不是缺口，写清楚）

- **v2 客户端**（未协商 `StoredAck`）仍按“写成功即退休”：这是为老协议保留的
  路径，设备级行仍互相隔离，但确认粒度只到 socket write。v3 客户端才是
  端到端确认。要彻底取消 v2 路径，得先停用 v2 协议，不在本条范围内。
- **真 Redis 用例未执行**：本机与 CI 都没有 Redis service，`streams_redis` 的
  budget 用例是 `#[ignore]`，只做编译验证（详见 `audit-h35-global-backlog.md`）。
- **广播不落队**是决策，不是待办；要改语义需要协议/产品另行拍板。

## 4. 子项文档

- `docs/archive/audit-h35-offline-budget.md`：离线全局预算、多设备记账、写超时与半帧。
- `docs/archive/audit-h35-remote-receipts.md`：跨 hub 回执与 outbox 退休。
- `docs/archive/audit-h35-device-inbox.md`：设备级离线行与 claim/ack 隔离。
- `docs/archive/audit-h35-global-backlog.md`：Redis Streams 全局 backlog 预算与背压。
- `docs/archive/audit-h29-redis-stream-retention.md`：不再用会裁 pending 的 `MAXLEN`。

## 5. 验证

- `cargo test -p wxlike-net --test offline_reconnect --locked`：5 passed（新增
  `a_broadcast_is_not_parked_for_offline_members`）。
- 其余用例见各子项文档；本批次不新增生产代码，只补语义回归与收口文档。

## 6. CI

本批提交 `2e3be48`：

- ci `46258961074` success：Ubuntu test 20m35s、macOS 18m8s、Windows 29m10s、
  coverage 18m57s；clippy、doc、fmt、unwrap、contract、pg-migration、native、
  e2e、performance、image、wasm 全绿。
- security `46258961098` success。
- audit `46258961204` success。
