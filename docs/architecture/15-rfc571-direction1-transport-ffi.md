# 15 · RFC #571 方向 1 设计/验收文档：传输层拆分 + Android FFI 实时长连接 + 端侧共享内核

> **文档性质**：RFC [#571](https://github.com/bear20252026/wxlike/issues/571) 方向 1（最高优先 · 产品体验突破）的设计与验收记录，docs-only 提交。
> **文档分支 / 文档 PR**：`rfc571-d1/docs-direction1` 已 rebase 到 `origin/main @ 00506601`（PR #578 squash 合并后 main tip）；文档 PR 即 [PR #584](https://github.com/bear20252026/wxlike/pull/584)（开放中，CI 运行中，**未宣称已绿/已合并**）。本分支**只改 `docs/`**，为 docs-only 提交。
> **代码事实来源（均为独立工作树，非本文档分支）**：
>
> | 阶段 | 分支 | 工作树 | 提交 / head | PR 状态（2026-12-18 收口时） |
> | --- | --- | --- | --- | --- |
> | 阶段一：传输层拆分 + FFI 实时 | `rfc571-d1/transport-client-split`（远端分支已删） | `/home/user/Doubao/chats/38455306599034882/wt/rfc-571-d1`（本地历史工作树） | squash 合并为 `e0c2d10a`（`e0c2d10ac24d8b3f9a2f37acebdc70bdb81208ca`，2026-12-18T01:37:37Z） | [PR #576](https://github.com/bear20252026/wxlike/pull/576) **已合并**；合并前 CI `gate` 全绿（合并记录） |
> | 阶段二：零 axum 静态守卫 | `rfc571-d1/ffi-zero-axum-guard`（远端分支已删） | `/home/user/Doubao/chats/38455306599034882/wt/rfc-571-guard2`（本地历史工作树） | 合并前最终 head `6cc7f1d8`；squash 合并为 `00506601`（`00506601b9ed736419d6815f559c7fd44139a9a7`，2026-12-18T04:41:00Z） | [PR #578](https://github.com/bear20252026/wxlike/pull/578) **已合并**；合并前 head `6cc7f1d8` 的 CI `gate` 全绿 |
> | 阶段三：端侧共享内核接线 | `rfc571-d1/client-kernel-wiring`（远端分支已删） | `/home/user/Doubao/chats/38455306599034882/wt/rfc-571-wiring`（本地历史工作树） | 合并前最终 head `68dc0e85`；分支内 5 个提交最终 squash 为 `8071d094`（`8071d094bf99be05e038af4a0c3e0087372059a8`，2026-12-18T04:14:32Z） | [PR #580](https://github.com/bear20252026/wxlike/pull/580) **已合并**；合并前 head `68dc0e85` 的 CI `gate` 全绿（含 22 个 client-core 单测与 `ffi_refresh_session` 真服务测试） |
>
> **撰写/收口日期**：2026-12-18。代码 PR #576/#578/#580 均已合并入 main（`e0c2d10a` / `00506601` / `8071d094`）；文档 PR #584 开放中，其 CI 结论以 PR checks 为准，本文不声称已绿或已合并。

---

## 1. 背景与目标

RFC #571《[0.8 / 1.0 架构演进 RFC] 拆解 crates/net 打通移动端长连接 + crates/message 上 PG + 业务域收敛》诊断的第 3 条结构性矛盾是：

> **`crates/net` 耦合客户端与服务端，锁死移动端实时长连接**：`crates/ffi/src/lib.rs` 明确声明"不碰 `crates/net`"（因 `crates/net` 把 QUIC 客户端与 `axum` 服务端 Hub 耦合在同一 crate 内）。后果：Android 端无法使用真实长连接实时推送，只能靠轮询或外部 Push 兜底。

RFC 给出的**方向 1（最高优先）**目标是：让桌面端与 Android `WxlikeClient` 共用同一套纯客户端实时传输层（零 `axum` / 零服务端依赖），落地步骤为：

1. **拆包**：从 `crates/net` 抽出轻量纯客户端传输 crate **`crates/transport-client`**（仅含 WS/QUIC 客户端连接、心跳、断线重连、帧编解码，**严格禁止依赖 `axum` / `tower` / 服务端存储**）；原 `crates/net` 仅保留服务端 Hub 并依赖协议帧 crate。
2. **接入 Android FFI**：`crates/ffi`（`WxlikeClient`）依赖 `crates/transport-client`，把实时入站消息/连接态事件直接通过既有回调推给 Kotlin UI，彻底告别纯轮询。
3. **端侧共用内核**：将桌面 `ui/src-tauri` 与 `crates/ffi` 的 outbox 幂等发送、401 续期状态机逐步下沉到共享端侧 crate，减少跨端重复代码。

RFC 原文给出的**两条验收标志**（逐字引用）：

> - `cargo tree -p wxlike-ffi` 中零 `axum` 依赖；
> - Android 真机/集成测试可在不断轮询情况下实时收到服务端推送消息。

本文把方向 1 归纳为**四个验收面**并在 [§6](#6-验收清单对账表) 逐条对账：

1. **拆包与依赖边界**：`transport-client` 纯客户端、`net` 仅服务端 Hub、`wire` 共享帧；
2. **FFI 实时长连接**：新增 FFI 方法与事件协议，经既有 `EventSink` 回调推送；
3. **端侧共享内核**：outbox 幂等 payload/节拍/单飞闸门与 401 续期单飞状态机下沉 `client-core`，FFI 与桌面各自接线；
4. **两条硬验收标志**：`wxlike-ffi` 生产依赖闭包零 `axum`（含静态守卫）；不断轮询实时收到推送（Rust 集成测试 + 待补 Android 真机）。

方向 1 与 RFC 的方向 2（`crates/message` 上 PG）、方向 3（业务域收敛）互相独立，按"小 PR + 真实集成测试 + 可回滚边界"推进，不做一次性大爆炸重写。

---

## 2. 阶段交付总览

| 阶段 | 主要交付 | 关键路径 | 状态（2026-12-18 收口） |
| --- | --- | --- | --- |
| 一（PR #576） | 新增 `wxlike-transport-client`；`net` 瘦身服务端化；framing 迁入 `wxlike-wire`；FFI 实时四方法 + 事件帧；WS 单测 4 项 + 真实服务端 FFI 推送集成测试；ffi-surface 合并时 42 records / 100 methods | `crates/transport-client/`、`crates/ffi/src/client/realtime.rs`、`server/tests/ffi_realtime_push.rs` | **已合并** main `e0c2d10a`（squash `e0c2d10ac…`）；合并前 gate 全绿 |
| 二（PR #578） | `scripts/check-ffi-no-axum.py` 静态离线守卫（exit 0/1/2、`--root`/`--json`、fail-closed）；接入 `scripts/dep_graph_guard.py` 既有 audit 入口；13 项单测；仅 3 文件、零 workflow/ci-jobs/Cargo 改动 | `scripts/check-ffi-no-axum.py`、`scripts/dep_graph_guard.py`、`scripts/tests/test_check_ffi_no_axum.py` | **已合并** main `00506601`（squash `00506601…`）；合并前 head `6cc7f1d8` gate 全绿。**2026-12-21 #681：该独立脚本与 13 项单测已删除，语义由 `dep_graph_guard.py` 的 `check_ffi_production_closure()` 直接消费 cargo metadata resolve 等价接管（见 §3.2、§6.1）** |
| 三（PR #580） | `client-core` 新增 `outbox_kernel`（节拍/批量/payload 准备/单飞闸门，9 个 `#[test]`）与 `refresh_kernel`（分类/单飞/轮换，13 个 `#[test]`，合计 22 单测）；FFI `refresh_session` 单飞续期；桌面 `decide_refresh` 响应校验与 `FLUSH_BATCH` 接线；ffi-surface 43 records / 101 methods；真实续期集成测试 | `crates/client-core/src/outbox_kernel.rs`、`crates/client-core/src/refresh_kernel.rs`、`crates/ffi/src/client/refresh.rs`、`server/tests/ffi_refresh_session.rs` | **已合并** main `8071d094`（squash `8071d094…`，15 文件 +1434/-45）；合并前 head `68dc0e85` gate 全绿 |

> 阶段一/二/三分别随 PR #576/#578/#580 合并入 main（`e0c2d10a` / `00506601` / `8071d094`）；阶段三基于含 PR #576 的 main，PR #578 为独立静态守卫，与阶段三无代码依赖。
>
> 中间 main 前进（非方向 1 代码）：方向 2 的 PgMessageStore 随 [#575](https://github.com/bear20252026/wxlike/pull/575) 合并（`dad082d0`），pg 测试加固随 [#582](https://github.com/bear20252026/wxlike/pull/582) 合并（`ff17b8ef`），其后 PR #580 合并为 `8071d094`、PR #578 合并为 `00506601`。

---

## 3. 架构与依赖边界

### 3.1 拆包结果与职责划分

#### `crates/transport-client`（包名 `wxlike-transport-client`，纯客户端传输层）

`crates/transport-client/Cargo.toml` 的依赖只有：`wxlike-core`、`wxlike-wire`（`features = ["frame-io"]`）、`tokio`、`anyhow`、`quinn`、`rustls`、`rustls-pki-types`、`serde`、`serde_json`、`sha2`、`hex`、`futures-util`、`tracing`、`tokio-tungstenite = "0.24"`。**没有 `axum` / `tower` / `hyper`，也没有任何服务端存储 crate（无 `rusqlite`/`wxlike-net`/`wxlike-message`）**。`insecure-lab` feature 默认关闭，仅测试/示例可跳过证书校验。

模块构成（`crates/transport-client/src/lib.rs`）：

| 模块 | 职责（以文件头注释与代码为准） |
| --- | --- |
| `ws.rs` | WebSocket 客户端载重：一条 Binary WS 消息 = 一个 bincode `WireFrame`；`ws_url()` 做 `http(s)://`→`ws(s)://` 映射；文本帧视为协议错误，WS Ping 自动回 Pong |
| `realtime.rs` | 纯客户端实时长连接编排：`Hello` 握手、`HelloAck`/`HelloReject` 处理、心跳、指数退避重连、`RealtimeEvent` 回调与 `RealtimeHandle`（Drop/`stop` 停后台任务） |
| `client.rs` | QUIC 客户端：一条到 hub 的长生命周期双向流（`Client`） |
| `transport.rs` | 客户端 QUIC 传输：TOFU 证书固定（`connect_tofu`/`TofuPins`）与自适应保活；跳过校验仅在 `insecure-lab` 后 |
| `heartbeat.rs` | 自适应心跳策略：`MIN_INTERVAL_MS=15_000`、`MAX_INTERVAL_MS=60_000`、`STEP_MS=5_000`、`STABLE_SUCCESSES=4`、`MAX_FAILURES=2`、`WEAK_RTT_MS=800`；空闲上限取 3 倍间隔并夹在 45–180s |
| `avalanche.rs` | 客户端防雪崩：频率漏斗 + 流量漏斗，仅在非活跃态生效（参照腾讯 Mars） |
| `diag.rs` | 网络诊断：host→ip:port 依次 ping/dns/tcp/http 检查并出报告 |

**非职责**：不监听端口、不承载服务端 Hub、不做服务端鉴权/路由/存储、不发 HTTP 业务请求（业务 HTTP 仍在 `crates/client` 的 `Http`/执行器路径）。

#### `crates/net`（包名 `wxlike-net`，仅服务端 Hub）

PR #576 后 `crates/net/src/lib.rs` 只导出服务端 hub 模块（`auth`/`conn`/`delivery`/`membership`/`metrics`/`mq_hub`/`offline`/`policy`/`proto`/`server`/`transport`）；`transport.rs` 从 410 行瘦身为约 60 行，**只保留服务端 QUIC 监听端点的证书生成/持久化与 `server_transport_config()`**。服务端 WS 网关所需的 `axum = { version = "0.8", features = ["ws"] }` 仍保留在 `crates/net/Cargo.toml`（这是服务端 crate，允许 axum）；其 `dev-dependencies` 新增 `wxlike-transport-client`（`insecure-lab`）仅供测试/示例驱动真实 hub。为兼容旧路径，`crates/net/src/lib.rs` 保留 `pub use wxlike_wire as wire; pub use wxlike_wire::framing;`。

#### `crates/wire`（包名 `wxlike-wire`，两端共享协议帧）

- `crates/wire/src/lib.rs`：`WireFrame` 枚举（bincode 编码，**新变体只能追加**，否则破坏旧 peer 字节兼容），含 `Hello{token}`、`HelloAck{user_id,session_id}`、`HelloReject{reason}`、`Msg(Envelope)`、`Ping` 及 v3/Hub-to-Hub 变体。
- `crates/wire/src/framing.rs`：从 `crates/net` 迁入的长度前缀帧（`u32 BE len || bytes`，`MAX_FRAME = 8 MiB`），仅在 `frame-io` feature 下编译（`tokio` 设为 optional，避免把 tokio 带进 wasm 闭包）。`crates/wire/Cargo.toml` 新增 `[features] frame-io = ["dep:tokio"]`；`transport-client` 与 `net` 均以 `features = ["frame-io"]` 引入。

#### 依赖方向

```text
wxlike-ffi ──► wxlike-transport-client ──► wxlike-wire (frame-io) ──► wxlike-core
     │                  └─► wxlike-core / tokio / quinn / rustls / tokio-tungstenite ...
     ├──► wxlike-client / wxlike-client-core / wxlike-client-native / wxlike-translation ...
     └──► （生产依赖闭包内无 wxlike-net / axum / tower / hyper）

wxlike-net（服务端 Hub，允许 axum）──► wxlike-wire (frame-io) / wxlike-mq / wxlike-message / rusqlite ...
```

`wxlike-ffi` **不依赖 `wxlike-net`**；服务端 Hub 与移动端 `.so` 之间只通过 `wxlike-wire` 协议帧与网络连接耦合。

### 3.2 依赖图证明（本地真实执行，2026-12-18 收口轮复跑）

以下为收口轮在本 VM 复跑的只读/离线检查（`cargo` 位于 `~/.cargo/bin`，非交互 shell 需 `export PATH="$HOME/.cargo/bin:$PATH"`）。**未执行 `cargo build`/`cargo test`/`cargo clippy`**；编译与测试结论以 CI gate 为唯一权威。

**(1) 合并后 main（docs 工作树 `rfc-571-docs` @ `8071d094`，即 PR #580 合并后 main）**：

- `cargo metadata --locked --offline --format-version 1`：退出码 0；
- `cargo tree -p wxlike-ffi --offline --locked --edges normal`：退出码 0，对输出 `grep -iE "axum|tower|hyper|wxlike-net"` **无匹配行**（`--edges normal` 即普通生产依赖边，不含 dev/build）；树内可见 `wxlike-transport-client v0.1.0`、`wxlike-client-core`、`wxlike-client-native`、`wxlike-translation` 等 workspace 边。

**(2) PR #578 合并前 head（`rfc-571-guard2` @ `6cc7f1d8`，纯 Python 静态守卫，零编译；收口轮实跑；该 head 已 squash 合并为 main `00506601`）——以下为 #681 之前的历史输出，`scripts/check-ffi-no-axum.py` 已在 #681 删除，命令不再存在**：

```text
$ python3 scripts/check-ffi-no-axum.py
check-ffi-no-axum: wxlike-ffi 普通生产依赖闭包干净（12 个 workspace crate，26 个外部 crate），未发现 axum, axum-core, tower, tower-http, hyper, wxlike-net。
exit=0

$ python3 scripts/dep_graph_guard.py
依赖图干净：45 成员，无环，分层方向合规，孤儿 6 个均在基线，孤岛 1 个均已登记 SEAM；FFI 生产依赖闭包零 axum/服务端 crate。
exit=0

$ python3 -m unittest discover -s scripts/tests -p 'test_check_ffi_no_axum.py'
Ran 13 tests in 0.393s — OK
```

> **2026-12-21 #681 更新（当前实现）**：独立脆守卫 `scripts/check-ffi-no-axum.py` 与其 13 项单测已删除；FFI 生产闭包断言内置于 `scripts/dep_graph_guard.py` 的 `check_ffi_production_closure(meta)`，直接消费 `cargo metadata --locked --format-version 1` 的 `resolve.nodes[].deps[].dep_kinds` 真实解析图：从 `wxlike-ffi` 节点 BFS，只沿 kind 为 null/normal 的边（含 target-specific normal；dep_kinds 全部为 dev/build 的边排除），禁包集合精确为 `axum`/`axum-core`/`tower`/`tower-http`/`hyper`/`wxlike-net`，命中输出完整依赖链并 exit 1；cargo metadata 非零退出、缺 resolve、缺 `wxlike-ffi`、入口无普通生产边/图为空、resolve 边畸形均 fail-closed（exit 2 或明确 finding），绝不静默跳过。`--metadata` 合成夹具同样执行该断言（夹具必须包含完整 resolve，缺 resolve 即 exit 2），不再是静默旁路。cargo-deny `[bans] deny` 是 workspace 全局禁用、无法按 `wxlike-ffi` 子图限定（`wrappers` 为"允许直接依赖但禁传递"的反向语义，`skip`/`skip-tree`/`dev`/`build`/`target` 仅为排除/过滤项），会误伤合法使用 axum 的 `wxlike-server`，故不采用 cargo-deny 方案。
>
> #681 工作树 `batch/681-ffi-guard-2026-12-21`（基线 origin/main `8b4ca5d1`）实跑：`python3 scripts/dep_graph_guard.py` exit 0（44 成员，FFI 生产闭包零禁包）；`python3 -m unittest scripts.tests.test_dep_graph_guard` 41 项 OK；`python3 -m unittest discover -s scripts/tests` 249 项 OK。上方 `check-ffi-no-axum.py` 输出仅为 PR #578 合并前历史记录。

---

## 4. FFI 实时长连接（阶段一，PR #576 已合并）

### 4.1 新增 FFI 方法与类型

`crates/ffi/src/client/realtime.rs` 在 `#[uniffi::export] impl WxlikeClient` 上新增四个方法（PR #576 合并时 ffi-surface 为 42 records / 100 methods；PR #580 合并后 main 为 43 records / 101 methods，见 §5.2）：

| 方法 | 签名要点 | 行为 |
| --- | --- | --- |
| `subscribe_events` | `fn(&self, sink: Box<dyn crate::EventSink>) -> Result<(), WxlikeError>` | 把壳侧 `EventSink` 注册进 `WxlikeClient.sinks`（`Arc<crate::core_handle::Sinks>`，与 `CoreHandle` 同一套扇出/分发线程机制）；可重复注册多个 sink |
| `start_realtime` | `fn(&self) -> Result<(), WxlikeError>` | 要求已有可用 access token（未登录返回 `unauthorized`，token 不可用返回 `invalid`）；**幂等**：已有会话直接 `Ok(())`；在进程级共享 tokio 运行时（`crates/ffi/src/runtime.rs`，worker 线程名 `wxlike-ffi-tokio`）上 `spawn_realtime` |
| `stop_realtime` | `fn(&self)` | 幂等：take 会话并 `handle.stop()`（abort 后台任务）；共享运行时随进程存活、绝不由会话关闭，不在 FFI 调用线程阻塞；凭据与本地缓存不受影响 |
| `realtime_status` | `fn(&self) -> RealtimeInfo` | 不联网的状态快照：`running` / `connected` / `attempts`（i64，握手成功后清零）/ `last_error`（正常在线为空串） |

新增 UniFFI Record `RealtimeInfo { running: bool, connected: bool, attempts: i64, last_error: String }`（`crates/ffi/src/types/core.rs`）。`WxlikeClient` 结构体新增 `sinks: Arc<crate::core_handle::Sinks>` 与 `realtime: Mutex<Option<realtime::RealtimeSession>>`（`crates/ffi/src/client/mod.rs`）；`Drop` 时先停实时会话、再 `sinks.wake_all()` 叫醒分发线程。

### 4.2 事件协议（JSON 帧 `kind` 以 `realtime.rs` 实际代码为准）

传输层 `RealtimeEvent`（`crates/transport-client/src/realtime.rs`）有五态：`Connected{user_id,session_id}`、`Message(Box<Envelope>)`、`Disconnected{reason}`、`Reconnecting{attempt}`、`Rejected{reason}`。FFI 回调把它们序列化为以下 JSON 帧，经 `Sinks::fan_out` 推给每个已注册 `EventSink`：

| `kind` | JSON 字段 | 触发时机 |
| --- | --- | --- |
| `realtime.connected` | `user_id: string`、`session_id: string` | WS 握手成功、收到服务端 `HelloAck`；同时把本地 `my_id` 更新为 `HelloAck.user_id` |
| `realtime.message` | `message: ChatMessage` | 收到服务端 `WireFrame::Msg(Envelope)`；**先落本地 Cache 再推送**（见 §4.3） |
| `realtime.disconnected` | `reason: string` | 连接断开（随后会自动退避重连） |
| `realtime.reconnecting` | `attempt: u32` | 即将进行第 `attempt` 次重连尝试 |
| `realtime.rejected` | `reason: string` | 凭据被服务端明确拒绝（`HelloReject`），**不再重连** |

> 序列化失败的内部兜底帧 `{"kind":"realtime.serialization_failed"}` 仅在 `serde_json::to_string` 异常时出现，不属于正常协议事件。

`EventSink` 是 `crates/ffi/src/core_handle/mod.rs` 中 `#[uniffi::export(callback_interface)]` 的回调接口：`fn on_event(&self, event_json: String)`。`Sinks`（`crates/ffi/src/core_handle/events.rs`）为每个 sink 配一条有界队列与专用分发线程（线程名 `wxlike-sink`，`batch=1`、`WORKER_TICK_MS=100`），`fan_out` 非阻塞入队；慢回调只卡它自己的分发线程，不阻塞实时任务与发送路径。`poll` 兜底形状保留，回调与 poll 是扇出关系而非二选一。

### 4.3 入站消息处理与连接生命周期

- **身份以服务端为准**：`realtime_callback` 初始 `my_id` 取本地缓存知识，收到 `Connected{user_id}` 后以 `HelloAck` 返回身份覆盖，保证 `ChatMessage.mine` 在 Rust 侧判定。
- **消息映射**：`envelope_message(env, my_id)`（`crates/ffi/src/client/mappers.rs`）把 `Envelope` 映射为 `ChatMessage`，与历史线 `row_to_message` 保持同一套渲染口径：`Text→text`、`Notice→system`、`Bytes→blob`、`Recall→recall`（按 `mine` 补"你/对方撤回了一条消息"）、`Custom` 走 `custom_fields`（voice/image 归一化、media_id/duration/waveform 透传）。
- **typing 忽略**：`env.is_typing()` 时 `envelope_message` 返回 `None`，回调层直接 `return`——瞬态 typing 信号不落缓存、不产生渲染行。
- **先落缓存再推**：`Some(message)` 时先 `cache.put_messages(std::slice::from_ref(&message))`，再 `fan_out` 推送 `realtime.message`，使壳侧收到事件时本地渲染缓存已可查。
- **握手与心跳**（`transport-client/src/realtime.rs`）：默认 `RealtimeConfig::new(base_url, token)` 为 `/ws` 路径（即 `ws://<host>/ws` 或 `wss://<host>/ws`）、建连/握手超时 10s、心跳间隔 20s（无入站流量时发 `WireFrame::Ping`）、重连退避 500ms 起、上限 30s。首帧发 `WireFrame::Hello{token}`（**只带凭据不带 user_id**，身份由服务端从 token 解析）；收到 `HelloAck` 置在线并回调 `Connected`，收到 `HelloReject` 进入 `Rejected` 并终止重连循环。
- **退避语义**：曾成功连接后断线（`had_connection=true`）重置 `attempt=0`、退避回到下限 500ms；从未连上即失败则退避倍增（`backoff = (backoff*2).min(max)`）；每次重连前发 `Reconnecting{attempt}`。`RealtimeHandle::stop()` 与 `Drop` 均幂等停止后台任务。
- **WS 载重**：`WsClient` 只收发 Binary 帧（bincode `WireFrame`），文本帧报错，WS 层 Ping/Pong 自动处理；`ws_url()` 支持 `http://`→`ws://`、`https://`→`wss://`、`ws(s)://` 原样保留，其它 scheme 报错。
- **载体说明**：FFI 实时长连接当前走 **WebSocket（`ws://.../ws`）**；`transport-client` 内的 QUIC 客户端（`client.rs`/`transport.rs`/`heartbeat.rs`）已随 crate 交付，但 FFI `start_realtime` 编排的是 `ws.rs` + `realtime.rs` 路径，QUIC 实时入口尚未在 FFI 暴露（见 §8、§10）。

### 4.4 与离线 B4 推送、history/unread 拉取的分工

实时长连接**不替代**既有离线与拉取链路，三者分工：

| 场景 | 承担通道 | 说明 |
| --- | --- | --- |
| App 在线、WS 已握手 | `realtime.message` / 连接态事件 | 服务端经 hub 实时推送，`EventSink` 回调，**不轮询** |
| App 后台/进程未起、WS 不在线 | B4 离线推送（FCM，见 `docs/mobile-acceptance.md` §6；当前 Android 壳未接入 FCM） | 推送只做唤醒/提醒，消息正文仍需上线后拉取 |
| 上线/重连后的缺口补齐 | `history` / `unread` 主动拉取 + 本地 Cache 去重 | 实时通道不保证离线期间消息不丢，历史拉取是权威补齐 |
| 发送侧离线/退避 | outbox 补发泵（阶段三共享内核，见 §5.1） | 发送与接收解耦，断线不丢待发消息 |

`crates/ffi/src/lib.rs` 的边界注释已从旧的"不碰 `crates/net`，实时性由 B4 推送 + history/unread 承担"更新为"不碰服务端栈，实时长连接只依赖 `wxlike-transport-client`；离线/退避仍由 outbox 与 history/unread 兜底"。

### 4.5 测试证据（已随 PR #576 合并入 main）

**(1) 纯客户端 WS 单测 `crates/transport-client/tests/ws_realtime.rs`（4 项，CI 可跑 `cargo test -p wxlike-transport-client`）**：

1. `ws_url_maps_http_schemes`：http/https/ws 基址映射与非法 scheme 报错；
2. `realtime_receives_server_push_without_polling`：本地起真实 TCP+WS 服务端，`HelloAck` 后服务端推 `Msg`，客户端经 `RealtimeEvent::Message` 收到，断言 `Connected`、`is_connected()`、`stop()` 后断开；
3. `realtime_reconnects_after_disconnect`：首连握手后服务端断连，客户端自动重连（`connected_count >= 2`、出现 `Reconnecting`、重连后收到消息）；
4. `realtime_stops_on_hello_reject`：服务端回 `HelloReject` 后客户端发 `Rejected` 且 100ms 内无后续事件（不重连），`status().last_error` 含拒绝原因。

**(2) 真实服务端 FFI 集成测试 `server/tests/ffi_realtime_push.rs`（1 项，CI 可跑 `cargo test -p wxlike-server --test ffi_realtime_push`）**：

`ffi_realtime_pushes_message_event_without_polling` 打真实 `start_stack(StackOptions::default())`（同一套 HTTP + WS 网关 + hub）：两个真实 `WxlikeClient`（Alice/Bob）注册并 `connect()`，经 HTTP 建立好友关系；Alice `subscribe_events(RecordingSink)` + `start_realtime()`，等待 `realtime.connected`（10s 超时）并断言 `realtime_status().running/connected`；Bob 走正常业务路径 `send_text`（断言 `OutboxState::Sent`）；Alice 的 sink 在**不调用任何拉取接口**的情况下收到 `realtime.message`，断言正文、`conv`、`sender` 与 `mine=false`；`stop_realtime()` 后状态翻转。测试用临时 SQLite 文件并在结束时清理 `-wal/-shm`。

> 以上均为 **Rust 侧集成测试**（含真实 WS 服务端与真实 `WxlikeClient` FFI 实现），**不是 Android 真机测试**；真机验收步骤见 [§7](#7-android-真机验收步骤待执行)。据合并记录，PR #576 合并前 CI `gate` 全绿；合并后 main 的测试结论以 GitHub CI 为准。

---

## 5. 端侧共享内核（阶段三，PR #580 已合并 main `8071d094`）

阶段三把与 IO 无关的端侧收敛点下沉到 `crates/client-core`（包名 `wxlike-client-core`），FFI 与桌面 `ui/src-tauri` 各自保留壳侧职责（取任务、发 HTTP、加密落盘、注入核心）。PR #580 分支内 5 个提交最终 squash 为 `8071d094`（合并前最终 head `68dc0e85`，合并前 CI `gate` 全绿）；squash 后共 15 文件、+1434/-45，其中 `outbox_kernel.rs` 335 行、`refresh_kernel.rs` 740 行、FFI `refresh.rs` 195 行、`ffi_refresh_session.rs` 66 行。

### 5.1 outbox 幂等发送内核（`crates/client-core/src/outbox_kernel.rs`，335 行，9 个 `#[test]`）

**节拍与批量常量（对齐 ffi/桌面既有口径，消除两端魔数）**：

- `BUSY_TICK = Duration::from_millis(1_000)`：在线且有积压时的补发节拍；
- `IDLE_TICK = Duration::from_secs(30)`：离线或空队列时的空闲节拍（待机省电，不秒级空转）；
- `FLUSH_BATCH: u32 = 20`：一轮 flush 最多发送任务数。

`PumpPolicy::next_tick(online, has_pending)` 真值表：仅 `online && has_pending` 返回 `BUSY_TICK`，其余三种组合（在线空队列、离线有积压、离线空队列）一律 `IDLE_TICK`——离线反复撞墙只会烧光退避额度。

**幂等 payload 准备 `prepare_send_payload(payload, task_id, conv_fallback)`（纯函数，不改入参）**：

- `conv`：payload 内已有非空字符串则原样保留；缺失/空串/非字符串时用 `conv_fallback`；两者皆空返回 `SendPayloadError::EmptyConv`（"队列里的这条没有目标会话"）；
- `idempotency_key`：缺失或为空串时补 `task_id`；已有非空 key（图片/回复自带）原样保留，不覆盖调用方键；
- 所有补齐在入参克隆体上进行。

**单飞闸门 `SendFlightGate` / `FlightGuard`**：按 `task_id` 的 `HashSet` 占用，`try_begin` 已在飞返回 `None`，否则返回守卫；`FlightGuard` Drop 自动释放（含 panic 展开），Mutex poison 时取回内部值继续。用于防止补发泵与用户重试并发发送同一条任务（服务端幂等去重，但请求翻倍）。

**接线点（已随 PR #580 合并入 main）**：

- FFI `crates/ffi/src/client/internal.rs` 的 `try_send` 删除内联 conv/key 补齐，改为 `prepare_send_payload(&task.payload, &task.task_id, &task.conv_id)`，失败映射为 `SendFailure::permanent`；
- FFI `crates/ffi/src/client/pump.rs` 节拍改为 `PumpPolicy::next_tick(online, pending)`；`crates/ffi/src/client/mod.rs` 删除本地 `BUSY_TICK/IDLE_TICK/FLUSH_BATCH` 常量，改从 `wxlike_client_core::outbox_kernel` 导入；
- 桌面 `ui/src-tauri/src/app_state/hub.rs` 的 `run_outbox_pump` 把硬编码 `20` 改为 `wxlike_client_core::outbox_kernel::FLUSH_BATCH`。

**设计边界（如实说明）**：`SendFlightGate` 已在 `client-core` 下沉并带单元测试，但截至合并入 main 的 PR #580（`8071d094`），**FFI 发送路径仍保留 `send_lock: Mutex<()>`（`crates/ffi/src/client/mod.rs`），`try_send` 尚未改用 `SendFlightGate::try_begin`，桌面泵也未接闸门**；闸门当前是"已就绪、待接线"状态，并发发送去重仍主要依赖服务端幂等键与既有 `send_lock`。

### 5.2 401 续期共享状态机（`crates/client-core/src/refresh_kernel.rs`，740 行，13 个 `#[test]`）

对齐 Android 壳侧 `SessionRefreshCoordinator`（`apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/session/SessionRefreshCoordinator.kt`）的语义，但只保留纯逻辑：壳侧负责真正发 HTTP、加密落盘与注入核心。

**(1) HTTP 响应分类 `RefreshReply` + `decide_refresh(status, body)`**：

| 变体 | 判定 | 语义 |
| --- | --- | --- |
| `Success { access_token, refresh_token, expires_at_ms }` | 2xx 且令牌对完整（兼容 `access_token`/`token`、`expires_at`/`expires_at_ms`） | 轮换成功 |
| `Invalid { reason }` | HTTP 401，或错误码 `REFRESH_INVALID`（兼容 `error` 字符串与 `error.code` 对象） | 服务端明确拒绝：refresh 过期/已消费/重放/缺失，壳侧应清会话降级 |
| `Transient { reason }` | 网络/5xx/其它非 2xx | 瞬时失败，凭证保留，稍后可重试 |
| `Rotated { reason }` | 2xx 但令牌对缺失/为空 | 旧 refresh 大概率已被一次性消费，需在宽限窗口内按策略重试 |

**(2) 协调结果 `RefreshOutcome` 与谓词**：`Refreshed` / `RefreshedUnpersisted`（落盘失败但进程内可用，不踢登录）/ `InjectionFailed`（注入核心失败，不踢登录）/ `Unavailable`（瞬时失败或轮换重试耗尽，凭证保留）/ `Failed`（明确拒绝，壳侧已清会话）。谓词：`carries_credential()`（`Refreshed`/`RefreshedUnpersisted`）、`requires_logout()`（仅 `Failed`）、`is_retryable()`（`Unavailable`/`InjectionFailed`）；`from_reply` 做纯分类到结果的默认映射。

**(3) 单飞协调器 `RefreshCoordinator`**：

- `RefreshPolicy { rotated_retry: u32 = 1 }`：轮换响应丢失时默认重试 1 次；
- `ROTATED_GRACE_WINDOW_MS = 120_000`（对齐 Kotlin 120s 宽限语义）、`ROTATED_RETRY_DELAY_MS = 300`（对齐 Kotlin `ROTATED_RETRY_DELAY_MS = 300L`）；
- `RefreshTicket::Leader(id)` / `Follower(id)`：`begin(now_ms)` 时无进行中轮次则成为 leader，否则成为 follower 复用同一轮；leader 执行 HTTP 后调 `complete(ticket, outcome)` 登记 `Done`，follower 用 `join(ticket)` 取同一份结果；`in_flight()` 可诊断；非 Leader 票/过期/重复 complete 返回 `None`，不覆盖已有结果；
- `rotated_retry_decision(policy, attempt)`：`attempt < rotated_retry` 返回 `Retry{delay_ms:300}`，否则 `GiveUp`（收敛为 `Unavailable`，不踢登录、不清凭证）。

**(4) 令牌轮换值对象 `rotate_tokens(current, new_access, new_refresh, new_expires_at_ms)`**：整体替换 access/refresh；`new_expires_at_ms <= 0` 时保留旧过期时间；旧 refresh 已被一次性消费，调用方必须整体覆盖持久化密文，不得残留旧值。

**(5) FFI 接线（`crates/ffi/src/client/refresh.rs`，195 行，已随 PR #580 合并）**：

- `RefreshFlight { coordinator: RefreshCoordinator, gate: Mutex<()>, done: Condvar }`：共享内核状态机 + 本端 Condvar 等待；
- `WxlikeClient::refresh_session()`（`#[uniffi::export]`）：无 refresh_token 直接 `unauthorized`；`begin` 后 leader 调 `perform_refresh`，follower 调 `wait_refresh`（上限 `REFRESH_WAIT = 25s`，覆盖两次 10s HTTP 超时 + 重试等待）；
- leader 的 `perform_refresh`：POST 公开端点 `/api/sessions/refresh`（**不带 Authorization**，body 仅 `{refresh_token}`），`decide_refresh` 分类；`Rotated` 时按 `should_retry_rotated` sleep 300ms 重试，耗尽转 `Unavailable`；
- `apply_refresh_outcome`：`Refreshed` 时经 `rotate_tokens` 计算新凭证并回灌内存槽（`set_token_memory` / `set_refresh_token_memory` / `set_expires_at_memory`）；`Failed` 时清空三个内存槽并 `set_online(false)`；
- 返回 UniFFI Record `SessionRefreshResult { refreshed: bool, retryable: bool, logout_required: bool, error: String }`（字段不含令牌，令牌经既有 `session_token()` / `session_refresh_token()` / `session_expires_at()` 访问器读取）。

ffi-surface 快照在 PR #580 合并后为 **43 records / 101 methods**（新增 `SessionRefreshResult` record 与 `WxlikeClient.refresh_session` method；`session_refresh_token` 为既有访问器，位于 `crates/ffi/src/client/lifecycle.rs`）。

**(6) 桌面接线（`ui/src-tauri`，仅响应校验与批量常量，无 401 状态机）**：

- `src/core_bridge/identity/part1.rs` 新增 `validate_refresh_reply(value)`：用 `refresh_kernel::decide_refresh(200, &value)` 校验，仅 `Success` 透传，否则返回 `BridgeError::Dependency("续期响应缺少可用的 access_token/refresh_token ...")`；`act_g02_identity_refresh` 在 POST `/api/sessions/refresh` 后调用它，避免把空成功透给前端；同文件 `refresh_reply_tests` 单测覆盖标准字段、`access_token` 别名、缺令牌对/空令牌拒绝；
- `src/app_state/hub.rs` 的 outbox 泵改用 `FLUSH_BATCH`（见 §5.1）。
- **边界**：桌面 Rust 侧**没有** `RefreshCoordinator`/单飞状态机/轮换重试编排；桌面续期仍走既有 `act_g02_identity_refresh` HTTP 路径（轮换/重放由服务端 `wxlike-identity::refresh` 裁决），共享内核在桌面侧目前只复用"响应形状校验"与"批量常量"两个纯逻辑点。

**(7) 集成测试 `server/tests/ffi_refresh_session.rs`（1 项，66 行，CI 可跑 `cargo test -p wxlike-server --test ffi_refresh_session`）**：

`ffi_refresh_session_rotates_tokens_and_reports_flags` 打真实 `start_stack`：注册用户后记录旧 access/refresh；第一次 `refresh_session()` 断言 `refreshed=true`、`retryable=false`、`logout_required=false`、`error` 为空，且 `session_token()`/`session_refresh_token()` 均已轮换；第二次续期成功且 access 再次变化（验证轮换链未被破坏）；结束前小睡 50ms 避免与后台 pump 竞争。

### 5.3 设计边界与未改 Kotlin 的事实

- 共享内核**只做纯逻辑**（分类、状态机、payload 准备、节拍常量），不发网络、不碰队列存储、不引新依赖；HTTP、加密落盘、核心注入仍在 FFI/桌面壳侧。
- **本轮未改 `apps/mobile-android`**：收口轮在 main 上核对 PR #576（`e0c2d10a^..e0c2d10a`）与 PR #580（`8071d094^..8071d094`）合并提交对 `apps/mobile-android` 的 diff 均为空；PR #578 仅改 3 个 `scripts/` 文件。Android 壳侧 `SessionRefreshCoordinator.kt`（`Flight(leader/follower)`、120s 宽限、300ms 重试）仍在 Kotlin 侧，阶段三是**语义对齐**（同一套不变量与常量），并非代码共享；Kotlin 壳尚未调用 `WxlikeClient.refresh_session`。
- 桌面侧本轮只接了续期响应校验与 `FLUSH_BATCH` 常量；桌面泵的完整单飞闸门、Kotlin 协调器下沉/替换均属后续工作（见 §10）。

---

## 6. 验收清单（对账表）

> 状态口径：**已合并**指代码已进入 main；**开放中**指 PR 已开但尚未合并、CI 以 checks 为准；**本地静态核对通过**指收口轮在本 VM 真实执行过只读检查；**受限/未完成**见 [§8](#8-未完成与受限项)。

| # | #571 方向 1 验收项 | 状态 | 证据（真实路径/命令/提交） |
| --- | --- | --- | --- |
| 1 | **拆包**：`crates/transport-client` 仅 WS/QUIC 客户端、心跳、断线重连、帧编解码，零 axum/tower/服务端存储 | **已合并**（PR #576 squash `e0c2d10a`）；收口轮本地静态核对通过 | `crates/transport-client/Cargo.toml` 依赖清单无 axum/tower/hyper/rusqlite；`src/lib.rs` 模块与 `src/realtime.rs`；main `8071d094` 上 `cargo tree` 无禁包（§3.2） |
| 2 | `crates/net` 仅保留服务端 Hub 并依赖协议帧 crate；framing 共享 | **已合并**（PR #576） | `crates/net/src/lib.rs`（仅服务端模块 + `wxlike_wire` 兼容导出）、`crates/net/src/transport.rs`（服务端端点）、`crates/wire/src/framing.rs` + `frame-io` feature |
| 3 | **FFI 接入实时长连接**：`subscribe_events/start_realtime/stop_realtime/realtime_status`，入站消息/连接态经既有回调推给原生壳 | **已合并**（PR #576，Rust 侧）；Kotlin 壳未接（§8） | `crates/ffi/src/client/realtime.rs`、`crates/ffi/src/core_handle/{events,mod}.rs`（Sinks 复用）、`crates/ffi/src/types/core.rs`（`RealtimeInfo`）、main ffi-surface 43/101（含实时四方法） |
| 4 | **端侧共用内核**：outbox 幂等发送、401 续期状态机下沉共享 crate，FFI/桌面接线 | **已合并**（PR #580 squash `8071d094`，合并前 head `68dc0e85` gate 全绿） | `crates/client-core/src/outbox_kernel.rs`、`refresh_kernel.rs`；`crates/ffi/src/client/{refresh,pump,internal,mod,lifecycle}.rs`；`ui/src-tauri/src/core_bridge/identity/part1.rs`、`app_state/hub.rs`；surface 43/101 |
| 5 | **验收标志①**：`cargo tree -p wxlike-ffi` 零 axum 依赖 | **已合并**（PR #578 squash `00506601`，合并前 head `6cc7f1d8` gate 全绿）；main `8071d094` 本地静态核对通过；**#681（2026-12-21）守卫改为 metadata 等价实现** | main `8071d094` `cargo tree` 无 axum/tower/hyper/wxlike-net；PR #578 head `6cc7f1d8` 上旧 `check-ffi-no-axum.py` exit 0（历史，脚本已删）；#681 起 `dep_graph_guard.py` 内 `check_ffi_production_closure()` 消费 cargo metadata resolve 强制同一禁包集合（§3.2、§6.1）。CI 以 gate 为准 |
| 6 | **验收标志②**：不断轮询实时收到服务端推送 | Rust 集成测试已随 PR #576 合并；**Android 真机未实测**（§8） | `crates/transport-client/tests/ws_realtime.rs` 4 项；`server/tests/ffi_realtime_push.rs` 真实 `start_stack` + `EventSink` 回调收消息、全程不调拉取接口（§4.5）。真机步骤见 §7 |
| 7 | 守卫与测试可在 CI 运行 | PR #578 已合并（历史：13 单测 + dep_graph 接线，squash `00506601`）；**#681（2026-12-21）旧脚本/旧测试删除，FFI 断言并入 `dep_graph_guard.py`，测试并入 `scripts/tests/test_dep_graph_guard.py`（41 项）**；PR #580 已合并（22 内核单测 + 续期集成测试，合并前 gate 全绿） | 当前：`python3 scripts/dep_graph_guard.py`（内置 FFI metadata 闭包断言，audit-rust job 既有入口，零 workflow 改动）、`python3 -m unittest scripts.tests.test_dep_graph_guard`；历史 PR #578 的 `check-ffi-no-axum.py`/`test_check_ffi_no_axum.py` 已在 #681 删除；Rust 测试清单见 §6.1 |
| 8 | 可回滚边界 | 已明确（§9） | 三阶段各自独立 PR/提交，可按阶段 revert；阶段三依赖已合并的 PR #576，回滚顺序见 §9 |

### 6.1 CI 可运行的集成/守卫测试清单

> 以下命令为 CI/本地可运行清单；**收口轮本 VM 只实际执行了 Python 守卫/单测与 `cargo metadata/tree`（见 §11），未执行任何 `cargo test`/`cargo build`/`cargo clippy`**。

| 类别 | 命令（仓库根执行） | 覆盖 |
| --- | --- | --- |
| 传输层单测 | `cargo test -p wxlike-transport-client` | `ws_realtime.rs` 4 项（WS 握手/推送/重连/拒绝） |
| FFI 实时集成 | `cargo test -p wxlike-server --test ffi_realtime_push` | 真实 `start_stack` + 双 `WxlikeClient` + `EventSink` 不轮询收消息 |
| FFI 续期集成 | `cargo test -p wxlike-server --test ffi_refresh_session` | 真实 `/api/sessions/refresh` 两次轮换与内存回灌（PR #580，已合并） |
| 共享内核单测 | `cargo test -p wxlike-client-core` | `outbox_kernel` 9 项 + `refresh_kernel` 13 项（节拍/payload/闸门、分类/单飞/轮换/重试） |
| 桌面续期单测 | `cargo test -p wxlike-ui`（`ui/src-tauri` 包名 `wxlike-ui`） | `identity/part1.rs::refresh_reply_tests` |
| FFI 零 axum 闭包断言（内置） | `python3 scripts/dep_graph_guard.py` | 环/分层/孤儿/SEAM + FFI 普通生产依赖闭包禁包（axum/axum-core/tower/tower-http/hyper/wxlike-net）；直接消费 cargo metadata resolve（dep_kinds 仅 null/normal 边，排除 dev/build），缺 resolve/缺入口/空图 fail-closed（#681 起；audit-rust job 既有入口，零 workflow 改动） |
| 依赖图守卫单测 | `python3 -m unittest scripts.tests.test_dep_graph_guard -v` | 41 项：FFI 直接/workspace 传递/外部 crate 传递/dev-only/build-only/干净/缺 resolve/缺入口/空图/target-specific/mixed + 分层/孤儿/白名单/SEAM/外部入口 |
| 契约快照 | `python3 scripts/check-ffi-surface.py`（以 CI `contract` job 为准） | ffi-surface main 当前 43/101（PR #580 合并后）；PR #576 合并时为 42/100 |

---

## 7. Android 真机验收步骤（待执行）

> **现状声明**：本环境为云主机 Linux，**无 Android 设备/模拟器、JDK17、Android SDK/NDK 与 `cargo-ndk`，未执行 APK 构建与真机联调**；`apps/mobile-android/README.md` 自身也注明其环境"未做 assembleDebug / .so 产出 / 真机运行"。以下步骤是给具备工具链的验收机器的操作手册，不是已完成记录。

### 7.1 构建与安装

```bash
cd apps/mobile-android

# 1) 交叉编译 Rust 动态库（缺 cargo/cargo-ndk/SDK/NDK/target 时脚本逐项报错并 exit 非 0，不伪造 .so）
./scripts/build-rust.sh debug        # 或 release；支持 arm64-v8a / armeabi-v7a / x86_64

# 2) 首次需补 Gradle wrapper（仓库未提交 gradle-wrapper.jar）
gradle wrapper --gradle-version 8.11.1 --distribution-type bin

# 3) 构建 APK（需 JDK17 + Android SDK；preBuild 的 checkFfiBindings 会校验生成绑定）
./gradlew assembleDebug

# 4) 安装到真机（MIUI 等可能拦截 adb install，需在手机上确认）
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

生成的 UniFFI Kotlin 绑定位于 `crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt`（构建期生成，仓库当前无 `generated/` 目录）；壳通过 JNA 按名加载 `libwxlike_ffi.so`。

### 7.2 Kotlin 壳接线（本轮未做，后续必做）

壳侧装配点已存在：`apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/WxlikeCore.kt` 第 412 行 `WxlikeClient(baseUrl, dbPath).let { WxlikeCore(it) }`，`WxlikeCore` 持有 `client: WxlikeClient` 并包装业务方法，但**当前没有调用任何本轮新增 FFI 方法**（全仓 grep 为空）。本轮共新增 **5 个 FFI 方法**：实时四方法 `subscribe_events` / `start_realtime` / `stop_realtime` / `realtime_status`（PR #576，已合并）与续期方法 `refresh_session`（PR #580，已合并）。接线要点：

1. 实现 `EventSink`（Kotlin 侧 `on_event(eventJson: String)`），把 JSON 经主线程 `Handler`/`Flow` 转发给 UI（参照 `CoreHandle` 事件在 iOS 转 `AsyncStream`、Android 转 `Flow` 的既有约定）；
2. 登录成功、拿到 access token 后调用 `client.subscribe_events(sink)` 注册，再 `client.start_realtime()`（幂等，重复调用安全）；
3. 顶栏/调试页用 `client.realtime_status()` 展示 `running/connected/attempts/last_error`；
4. 登出/销毁时 `client.stop_realtime()`（`WxlikeClient.close()` 亦会经 Drop 停止会话）；
5. 401 续期可在壳侧 `SessionRefreshCoordinator` 中评估改调 `client.refresh_session()`（PR #580 已合并），或保留 Kotlin 协调器、仅共享协议语义（见 §8、§10）。

### 7.3 真机手工验收场景（全程不轮询 history/unread）

1. **登录与握手**：登录后 `start_realtime()`，观察回调先收到 `realtime.connected`（`user_id` 与登录用户一致、`session_id` 非空），`realtime_status().connected=true`；
2. **实时收消息**：另一台设备/服务端向该会话发消息，Android 端在**不发起任何拉取请求**的情况下收到 `realtime.message`，`message.text/conv/sender/mine` 正确，UI 即时渲染；
3. **断网重连**：飞行模式/断开 Wi-Fi 后观察 `realtime.disconnected` → 恢复网络后 `realtime.reconnecting{attempt}` → `realtime.connected`，重连后消息可继续到达；
4. **凭据拒绝**：使用失效/被吊销 token 启动，观察 `realtime.rejected{reason}` 且**不再自动重连**（需重新登录后再 `start_realtime`）；
5. **停止与重建**：`stop_realtime()` 后 `realtime_status().running=false`；再次 `start_realtime()` 可重新建连；
6. **离线兜底对照**：杀进程/后台期间由 B4 推送唤醒（需先接入 FCM，当前未接入），上线后经 history/unread 补齐缺口——确认实时通道与拉取/推送不重复、不丢消息。

验收记录应附：设备型号/Android 版本、APK 版本与 `libwxlike_ffi.so` ABI、回调事件日志（含时间戳与 `kind`）、断网/重连录屏或日志；**没有真机记录前，验收标志②的"Android 真机"部分保持未完成**。

---

## 8. 未完成与受限项

1. **Android 真机未在本环境实测**：无设备/SDK/NDK，§7 步骤为待执行手册；Rust 集成测试不能替代真机验收。
2. **Kotlin 壳未改、未调用 5 个新 FFI 方法**：`apps/mobile-android` 在 PR #576/#580 合并提交中 diff 为空、PR #578 仅改 `scripts/`（收口轮已核对）；`WxlikeCore.kt` 未调用 `subscribe_events/start_realtime/stop_realtime/realtime_status/refresh_session`。
3. **Kotlin `SessionRefreshCoordinator` 仍在壳侧**：阶段三仅做语义对齐（120s 宽限、300ms 重试、leader/follower 单飞、Invalid 才降级），未把 Kotlin 协调器替换为 `WxlikeClient.refresh_session`，也未改 Kotlin 代码。
4. **`SendFlightGate` 已下沉但未替换发送路径**：`outbox_kernel` 的单飞闸门当前无 FFI/桌面发送路径调用；FFI 仍保留 `send_lock: Mutex<()>`，`try_send` 未改用 `try_begin`，桌面泵同样未接闸门；并发发送去重仍依赖服务端幂等键与既有 `send_lock`。
5. **FFI 实时走 WS 而非 QUIC**：`transport-client` 内 QUIC 客户端已随 crate 交付，但 FFI `start_realtime` 编排的是 `ws://.../ws` WebSocket 路径；QUIC 实时入口尚未在 FFI 暴露与验证。
6. **桌面 Rust 侧无 401 状态机**：桌面仅在 `identity.refresh` 成功响应上接 `decide_refresh` 校验（`validate_refresh_reply`）与 `FLUSH_BATCH` 常量；没有 `RefreshCoordinator`/单飞/轮换重试编排，续期 HTTP 与轮换裁决仍在既有桌面路径与服务端。
7. **CI 结果以 gate 为准**：PR #576/#578/#580 合并前 head 的 CI `gate` 全绿均为合并记录事实（#578 合并前 head `6cc7f1d8`、#580 合并前 head `68dc0e85`）；文档 PR #584 开放中，其 CI 以 checks 为准，本文不声称已绿或已合并；合并后 main CI 以 GitHub 为准。
8. **B4 离线推送（FCM）未接入**：Android 壳无 FCM 依赖/调用（见 `docs/mobile-native/acceptance-map.md`），离线唤醒仍缺一环；实时长连接只覆盖在线场景。
9. **文档 PR #584 开放中**：`rfc571-d1/docs-direction1` 已 rebase 到 `00506601` 并推送，文档 PR 即 [PR #584](https://github.com/bear20252026/wxlike/pull/584)（docs-only）；其 CI 运行中，未宣称已绿/已合并。
10. **文档分支仅改 `docs/`**：本文档不包含代码改动；代码事实以 PR #576/#578/#580（均已合并，`e0c2d10a`/`00506601`/`8071d094`）为准，若 Android 真机验收完成或文档 PR #584 合并，需回补 §2、§6、§8 与 §11。

---

## 9. 回滚边界

三阶段互相独立，均可按阶段单独 revert，不做一次性大爆炸回滚：

| 阶段 | 回滚方式 | 注意事项 |
| --- | --- | --- |
| 阶段一 PR #576（**已合并** main `e0c2d10a`，squash 提交 `e0c2d10ac24d8b3f9a2f37acebdc70bdb81208ca`） | 如需回滚：在 main 上 `git revert e0c2d10ac24d8b3f9a2f37acebdc70bdb81208ca`（squash 合并提交；原三提交不在 main 历史上）；远端分支 `rfc571-d1/transport-client-split` 已删 | 涉及 `crates/net` 测试 import 路径、`crates/wire` framing 迁移、`ui/src-tauri/Cargo.toml` 测试 dev-dep（`wxlike-net`）与 ffi-surface 快照；revert 后 `crates/net` 恢复含客户端代码的旧形态 |
| 阶段二 PR #578（**已合并** main `00506601`，squash 提交 `00506601b9ed736419d6815f559c7fd44139a9a7`） | 如需回滚：在 main 上 `git revert 00506601b9ed736419d6815f559c7fd44139a9a7`（squash 合并提交；`6cc7f1d8` 是合并前 head，远端分支已删） | 仅移除 `scripts/check-ffi-no-axum.py`、`dep_graph_guard.py` 中 `check_ffi_no_axum()` 接线与 13 项单测；**零 `ci/jobs/**`、`.github/workflows/**`、Cargo 改动**，无 CI 片段需要回滚；`--metadata` 夹具路径本就不触发守卫 |
| 阶段三 PR #580（**已合并** main `8071d094`，squash 提交 `8071d094bf99be05e038af4a0c3e0087372059a8`） | 如需回滚：在 main 上 `git revert 8071d094bf99be05e038af4a0c3e0087372059a8`（squash 合并提交；分支内 5 个提交不在 main 历史上）；远端分支 `rfc571-d1/client-kernel-wiring` 已删 | 阶段三基于已合并的 PR #576，**若回滚 PR #576 须先回滚 PR #580**；revert 后 FFI `refresh_session`、桌面 `validate_refresh_reply`/`FLUSH_BATCH` 接线与 surface 43/101 快照一并移除，`client-core` 两个新模块删除 |

回滚后应分别跑对应守卫/测试确认恢复到阶段前状态；阶段二的静态守卫只校验 `wxlike-ffi` 生产闭包，与阶段一/三是否合并无关，main 基线同样干净。

---

## 10. 后续工作

1. **Kotlin 壳接线 + Android 真机验收**（验收标志②的真机闭环）：在 `WxlikeCore.kt` 实现 `EventSink`→`Flow`，登录后 `subscribe_events` + `start_realtime`，按 §7.3 场景留证；真机通过后回填本文 §8 第 1/2 项状态。
2. **文档 PR #584 收口**：代码 PR #576/#578/#580 均已合并（`e0c2d10a`/`00506601`/`8071d094`，合并前 gate 全绿）；文档分支已推送为 PR #584（开放中，CI 以 checks 为准），合并后本文档状态以 main 为准。
3. **Kotlin 续期协调器收敛**：评估把 `SessionRefreshCoordinator` 的单飞/轮换语义切换到 `WxlikeClient.refresh_session`（或明确保留壳侧实现、仅共享协议语义），消除第四套续期实现漂移。
4. **`SendFlightGate` 接线替换 `send_lock`**：在 FFI pump/用户重试与桌面重发泵接入 `try_begin`，补并发单测，验证请求数不翻倍。
5. **QUIC 实时通道评估**：在移动端网络环境验证 `transport-client` QUIC 路径（TOFU/自适应心跳）相对 WS 的收益，决定是否在 FFI 暴露 QUIC 实时入口。
6. **B4 FCM 离线推送接入**：补齐 Android 离线唤醒，与在线实时通道、history/unread 拉取形成完整到达链路。
7. **方向 2 / 方向 3 独立推进**：方向 2 的 PgMessageStore 已随 PR #575（`dad082d0`）合并；方向 3 阶段一/二见 PR #577/#579；#582（`ff17b8ef`）为 pg 测试加固，均非方向 1 代码，本文不覆盖其设计。

---

## 11. 验证命令与本地静态检查结果

**收口轮（2026-12-18，本 VM 真实执行）**：

| 命令 | 工作树 | 结果 |
| --- | --- | --- |
| `cargo metadata --locked --offline --format-version 1` | `rfc-571-docs` @ `8071d094`（PR #580 合并后 main） | exit 0 |
| `cargo tree -p wxlike-ffi --offline --locked --edges normal` | `rfc-571-docs` @ `8071d094` | exit 0；`grep -iE "axum|tower|hyper|wxlike-net"` 无匹配 |
| `python3 scripts/check-ffi-no-axum.py` | `rfc-571-guard2` @ `6cc7f1d8`（PR #578 合并前 head，已 squash 为 `00506601`） | exit 0：12 workspace crate / 26 外部 crate，无禁包 |
| `python3 scripts/dep_graph_guard.py` | `rfc-571-guard2` @ `6cc7f1d8`（同上 head） | exit 0：`依赖图干净：45 成员 ... FFI 生产依赖闭包零 axum/服务端 crate。` |
| `python3 -m unittest discover -s scripts/tests -p 'test_check_ffi_no_axum.py'` | `rfc-571-guard2` @ `6cc7f1d8`（同上 head） | `Ran 13 tests in 0.393s — OK` |
| `python3 -c "json.load(open('contracts/mobile/ffi-surface.json'))"` 计数 | `rfc-571-docs` @ `8071d094` | 43 records / 101 methods |
| `grep -c "#\[test\]" crates/client-core/src/{outbox,refresh}_kernel.rs` | `rfc-571-docs` @ `8071d094` | outbox 9 + refresh 13 = 22 |

**开发期历史轮（2026-12-18 早些时候）**：在 PR #576 分支工作树曾实跑 `cargo metadata/tree`（exit 0、无禁包）、`check-ffi-no-axum.py` 与 13 项守卫单测；在 PR #580 分支工作树曾核对 ffi-surface 43/101 与内核 22 个 `#[test]`。这些是合并/rebase 前的分支状态记录，最终以收口轮复跑与 CI 为准。

**未在本 VM 执行**：`cargo build`、`cargo test`、`cargo clippy`、`cargo-ndk` 交叉编译、`./gradlew assembleDebug` 与任何真机操作（按任务要求不把未执行项写成结果）。**CI gate（PR #576/#578/#580 合并前 gate、文档 PR #584 开放 checks 与合并后 audit/contract/pg-integration 等 job）是编译、测试与合并的权威**；本文本地检查仅证明撰写时离线静态视图与脚本守卫通过。

---

## 12. 事实来源

- RFC 原文：<https://github.com/bear20252026/wxlike/issues/571>（方向 1 步骤与两条验收标志）。
- PR #576（**已合并**）：<https://github.com/bear20252026/wxlike/pull/576>，squash 合并提交 `e0c2d10ac24d8b3f9a2f37acebdc70bdb81208ca`（main tip `e0c2d10a`，2026-12-18T01:37:37Z），远端分支 `rfc571-d1/transport-client-split` 已删；本地历史工作树 `/home/user/Doubao/chats/38455306599034882/wt/rfc-571-d1`。
- PR #578（**已合并**）：<https://github.com/bear20252026/wxlike/pull/578>，squash 合并提交 `00506601b9ed736419d6815f559c7fd44139a9a7`（main tip `00506601`，2026-12-18T04:41:00Z），合并前 head `6cc7f1d8`（CI gate 全绿），远端分支 `rfc571-d1/ffi-zero-axum-guard` 已删；仅 3 文件（`scripts/check-ffi-no-axum.py`、`scripts/tests/test_check_ffi_no_axum.py`、`scripts/dep_graph_guard.py`）；本地历史工作树 `/home/user/Doubao/chats/38455306599034882/wt/rfc-571-guard2`。
- PR #580（**已合并**）：<https://github.com/bear20252026/wxlike/pull/580>，squash 合并提交 `8071d094bf99be05e038af4a0c3e0087372059a8`（main tip `8071d094`，2026-12-18T04:14:32Z），合并前最终 head `68dc0e85`（CI gate 全绿），远端分支 `rfc571-d1/client-kernel-wiring` 已删；本地历史工作树 `/home/user/Doubao/chats/38455306599034882/wt/rfc-571-wiring`。
- 关键代码文件：
  - `crates/transport-client/src/{lib,realtime,ws,transport,heartbeat,avalanche,diag,client}.rs`、`crates/transport-client/tests/ws_realtime.rs`、`crates/transport-client/Cargo.toml`；
  - `crates/net/src/{lib,transport}.rs`、`crates/net/Cargo.toml`；`crates/wire/src/{lib,framing}.rs`、`crates/wire/Cargo.toml`；
  - `crates/ffi/src/client/{realtime,mappers,refresh,pump,internal,mod,lifecycle,identity}.rs`、`crates/ffi/src/core_handle/{events,mod}.rs`、`crates/ffi/src/{lib,types/core}.rs`、`crates/ffi/Cargo.toml`；
  - `crates/client-core/src/{outbox_kernel,refresh_kernel}.rs`；
  - `server/tests/{ffi_realtime_push,ffi_refresh_session}.rs`；
  - `ui/src-tauri/src/core_bridge/identity/part1.rs`、`ui/src-tauri/src/app_state/hub.rs`、`ui/src-tauri/Cargo.toml`；
  - `scripts/check-ffi-no-axum.py`、`scripts/dep_graph_guard.py`、`scripts/tests/test_check_ffi_no_axum.py`；
  - `contracts/mobile/ffi-surface.json`（main 当前 43/101；PR #576 合并时 42/100）；
  - `apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/WxlikeCore.kt`、`apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/session/SessionRefreshCoordinator.kt`、`apps/mobile-android/README.md`；
  - `docs/mobile-acceptance.md`（B4/FCM 与 APK 构建说明）、`docs/mobile-native/acceptance-map.md`（推送未接入现状）。
- 文档分支 / 文档 PR：`rfc571-d1/docs-direction1`（基于 `00506601`），文档 PR 为 [PR #584](https://github.com/bear20252026/wxlike/pull/584)（开放中，CI 以 checks 为准）；本文为 docs-only 记录，除 `docs/` 下文件外未修改任何代码或配置。

> 后续文档 PR #584 合并、CI 状态变化或 Android 真机验收完成后，应回补 §2、§6、§8 与 §11。
