# A3：MqHub 运行时隔离与并发投递实测

- 日期：2026-12-28
- 分支/基线：`arch/converge-ffi-storage`（在 `9db683b5` 之上，PR #736）
- 对应路线：`docs/architecture/roadmap.md` Phase A3

## 改动范围

生产热路径上会阻塞的同步调用统一移到 Tokio blocking pool，保留原有 fail-open / fail-closed 语义：

- `server/src/stack/hub.rs`：`PlatformDevices::devices_of`、`PlatformPolicy`（`blocked`/`muted`/`secret_ttl_ms`/`send_gate`/`direct_allowed`，其中发送闸门的原子 `check_and_record` + `record` + `moderate_for_send` 整体在 blocking pool 执行）、`PlatformRules::rule_of`、`PlatformMembership::members_of` 全部 `spawn_blocking`；`JoinError` 不静默放行（策略类仍 fail-open，成员/设备查询返回错误）。
- `server/src/history/mod.rs`：`HistoryAuth::from_request_parts` 的 `lookup_token` 移入 blocking pool。
- `crates/net/src/mq_hub/handshake.rs`：Hello 认证移入 blocking pool，blocking pool 不可用时 fail-closed 拒绝握手。
- `crates/net/src/mq_hub/session.rs`：逐帧吊销检查改为 async 并通过 blocking pool 执行，`JoinError` 按已吊销断流。
- `crates/net/src/offline.rs`：`SqliteOffline` 内部改为 `Arc<Mutex<Connection>>` + `Arc<AtomicUsize>`，原同步实现下沉为 `*_blocking`，`OfflineStore` 的 `enqueue`/`claim`/`ack`/`release`/`depth` 全部在 blocking pool 执行；`drain` 经 `claim`/`ack` 自动 offload。

## 测试方法

`server/tests/seq_concurrency_api.rs` 使用真实 HTTP + QUIC 起栈和文件 SQLite 同步后端；只收不发的 watcher 经 QUIC/transport client 订阅会话，不依赖测试串行锁。测试 harness 保持 `worker_threads = 4`（删除了 `#735` 的 `SERIAL_TEST_LOCK` 与 8 worker 变通，两个用例可由 harness 并行运行）。

每个发送请求在发起前记录 `Instant`，watcher 收到对应文本帧时记录到达时刻，按发送编号配对得到端到端延迟样本（覆盖鉴权、成员、风控/审核、归档与 MqHub 投递全链路）。CI 预算（跨平台）：

- 端到端投递 p95 ≤ **10000 ms**
- 端到端投递 p99 ≤ **15000 ms**

预算依据：本地 Linux debug 实跑 p95≈0.27s；GitHub `windows-latest` 首次实跑（CI run `52229894772`）50 路并发 p95=5563ms / p99=5566ms，主要来自 Windows 文件 SQLite 串行事务/fsync 抖动。预算为跨 OS 调度与落盘留出余量，同时仍远低于同步 DB 饿死 worker 时的 60s 请求超时/挂死，可把投递尾部失控变成明确失败。超预算时 `assert_delivery_budget` 立即失败，并在输出打印 `[delivery-budget]` 实测行。

## 本地实测结果

命令（首次编译/链接较慢；Linux debug 构建，`OPENSSL_NO_VENDOR=1` 使用系统 OpenSSL）：

```text
cargo fmt --all -- --check
OPENSSL_NO_VENDOR=1 cargo test --offline -p wxlike-server --test seq_concurrency_api -- --nocapture
OPENSSL_NO_VENDOR=1 cargo test --offline -p wxlike-net --lib
python3 -m unittest discover -s ci/jobs/tests -p 'test_docs_truth.py'
python3 -m unittest discover -s ci/jobs/tests -p 'test_progress_snapshot.py'
```

验证结果：`seq_concurrency_api` 2 passed，`wxlike-net --lib` 52 passed；`test_docs_truth` 8 tests OK，`test_progress_snapshot` 11 tests OK。

输出摘要（2026-12-28）：

```text
[delivery-budget] 单发送者 50 路节流: n=19 p95=165ms p99=165ms max=165ms budget p95<=3000ms p99<=5000ms
test single_sender_burst_is_throttled_with_honest_429_and_history_matches ... ok
[delivery-budget] 50 路并发 seq: n=50 p95=265ms p99=270ms max=270ms budget p95<=3000ms p99<=5000ms
test concurrent_group_sends_have_contiguous_seq_and_match_ws_push ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 5.14s
```

> 上述本地输出采于预算初值 3000/5000ms 时；CI Windows 首轮实测后常量已调整为 10000/15000ms，本地样本值不变。

| 用例 | 样本数 | p95 | p99 | max | 结果 |
| --- | ---: | ---: | ---: | ---: | --- |
| 50 路并发（5 发送者 × 10，文件 SQLite） | 50 | 265 ms | 270 ms | 270 ms | 通过，seq 连续且 HTTP/推送集合一致 |
| 单发送者 50 路节流突发 | 19 | 165 ms | 165 ms | 165 ms | 通过，19 放行 + 31 个 429 且历史一致 |

## 结论与边界

- A3 验收项在本地真实起栈 + 同步 SQLite 压力下可复现，p95/p99 远低于 CI 预算，未观察到 WS/QUIC 连接断流或 seq 断言放宽。
- 附带修复 `crates/net/tests/reliable_msg.rs::duplicate_ids_from_different_senders_are_both_kept`：归档移入 blocking pool 后，跨连接调度可能让后发的同 id 帧先落库；测试先等待 alice 首条消息持久化再让 bob 发送同 id，保留“全局唯一键、首写者保留 id”的原断言（本地 11 passed，关键用例连跑 3 次通过）。
- 该测试是单进程内真实起栈（内存 MQ + 文件 SQLite），不等同生产 PG/多实例签收；生产 PG 多实例与同步桥去化仍归 Phase A1/A2（`G00-04-PG` 保持 open）。