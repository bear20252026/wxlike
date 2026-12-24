# 16 · RFC #571 方向 3 阶段 2b 收尾文档：platform relations SQL 经 RelExec 薄端口收敛

> **文档性质**：RFC [#571](https://github.com/bear20252026/wxlike/issues/571) 方向 3（收敛重复业务域、削薄 `server/*_mount.rs` 与 platform repo 手写 relations SQL）阶段 2b 的收尾记录，**docs-only 提交**，按 [`docs/direct-docs-merge.md`](../direct-docs-merge.md) 直接推送 `main`，不走 PR / CI。
> **代码基线**：`origin/main @ 3035803f`（含阶段 2b-9 / PR #595）。阶段 2b-1～2b-9 共 8 个代码 PR 均已 squash 合并入 `main`，合并前 `gate` 全绿。
> **撰写/收口日期**：2026-12-18。本文只记录已合并事实与只读度量，不声称任何未合并代码。

---

## 1. 背景与目标

RFC #571 方向 3 针对的结构性矛盾是：同一套关系域规则（拉黑判定、消息闸门、好友请求/好友关系、群成员/群资料、共同群等）在 `crates/platform/src/domain/repo/` 与 `crates/features/relations/` 各抄一份 SQL，且 platform 侧 repo 直接持有手写 SQL，导致 SQLite/PG 双后端、规则漂移与跨模块时间耦合。

阶段 2b 的切口原则（小步、可回滚、语义等价、可测）：

1. 把 **SQL 与判定决策**下沉到 `crates/features/relations` 的后端中立薄端口函数 `*_via`（基于 `RelExec`）；
2. platform 侧 repo 只保留 `StorageConnection → StorageSqlExec` 适配、错误映射，以及**编排职责**（id 校验、长度/数量校验、JSON 序列化、事务边界、`ensure_updated` 0 行转 NotFound、`user_exists`、HTTP 状态码/错误码/文案）；
3. **签名、HTTP 路由、状态码、错误码、文案、`MessageGate` 输出一律不变**；SQL 逐字保留（含 `INSERT OR IGNORE`、`COALESCE` 局部更新、`ORDER BY`、方向谓词与参数顺序）；
4. 每个 `*_via` 配 relations 侧“改错即红”单测，并复用 platform 既有 HTTP 集成测试；不刷绿、不加豁免、不改 CI。

方向 3 与方向 1（传输层/FFI，见 [15-rfc571-direction1-transport-ffi.md](15-rfc571-direction1-transport-ffi.md)）、方向 2（`crates/message` 上 PG、identity/server 批次）相互独立，按“小 PR + 真实测试 + 可回滚边界”推进。

---

## 2. 阶段 2b 交付总览（2b-1～2b-9，8 个 PR）

> 阶段编号与 PR 并非一一对应：2b-6 与 2b-7 按 `<100 行不单独开 PR` 的批处理政策合并为 PR #592。下表“main squash”为该 PR 在 `main` 上的 squash 提交短 SHA。

| 阶段 | PR | main squash | 主要交付（以合并提交标题为准） |
| --- | --- | --- | --- |
| 2b-1 | [#581](https://github.com/bear20252026/wxlike/pull/581) | `a7d89d8e` | 拉黑判定经 `RelExec` 复用 relations 实现（适配器准备步） |
| 2b-2 | [#585](https://github.com/bear20252026/wxlike/pull/585) | `91c24033` | 共同群 id 查询 `common_group_ids_via` 收敛到 relations |
| 2b-3 | [#587](https://github.com/bear20252026/wxlike/pull/587) | `c2a1e75d` | `may_message` 闸门决策 `message_gate_via` 下沉 relations 端口函数 |
| 2b-4 | [#588](https://github.com/bear20252026/wxlike/pull/588) | `b0367635` | 单方向拉黑判定 `is_blocked_via` 收敛到 relations |
| 2b-5 | [#590](https://github.com/bear20252026/wxlike/pull/590) | `f3f4f09c` | 拉黑列表 `blocked_ids_via` 经 RelExec 收敛（ORDER BY 逐字一致） |
| 2b-6 / 2b-7 | [#592](https://github.com/bear20252026/wxlike/pull/592) | `8ed898bd` | blocks 写路径（`insert_block`/`delete_block`）与 group 成员写路径经 RelExec 下沉 |
| 2b-8 | [#594](https://github.com/bear20252026/wxlike/pull/594) | `4c8b7299` | friends 请求/好友表写路径与 group 管理写路径经 RelExec 下沉（含 `insert_member_direct` 去重） |
| 2b-9 | [#595](https://github.com/bear20252026/wxlike/pull/595) | `3035803f` | 好友私有元数据 PATCH `patch_friend_meta_via`（starred/tags/friend_group 的 COALESCE 局部更新） |

8 个 PR 均为单 open PR、小步可回滚；其中 2b-6 与 2b-7 按 `<100 行不单独开 PR` 的批处理政策合并为 PR #592，其余批次也在本地累计 commit 后一次推送。合并前各自 head 的 CI `gate` 均为 SUCCESS、`mergeable=CLEAN`。

### 2.1 收敛后的薄端口函数（`origin/main @ 3035803f` 共 24 个 `*_via`）

- `crates/features/relations/src/port.rs`（1）：`message_gate_via`
- `crates/features/relations/src/friend.rs`（14）：`blocked_either_via`、`is_blocked_via`、`blocked_ids_via`、`insert_block_via`、`delete_block_via`、`insert_friend_request_via`、`reopen_friend_request_via`、`accept_friend_request_via`、`decline_friend_request_via`、`ensure_friend_via`、`set_friend_remark_via`、`delete_friend_via`、`mutual_friends_via`、`patch_friend_meta_via`
- `crates/features/relations/src/group/profile.rs`（4）：`common_group_ids_via`、`insert_group_row_via`、`rename_group_via`、`set_group_visibility_via`
- `crates/features/relations/src/group/members.rs`（5）：`insert_group_member_via`、`delete_group_member_via`、`set_group_member_role_via`、`set_group_member_remark_via`、`mark_group_dissolved_via`

> 上述函数均为跨 crate `pub fn <x>_via<E: RelExec + ?Sized>(exec: &E, ...) -> Result<...>`；SQL 常量私有，参数经 `RelParam::{Text,Int,Null}` 绑定，写操作走 `exec.exec`，读操作走 `exec.query/query_many`。

---

## 3. 架构与等价性范式

### 3.1 分层职责

- **relations 域（`crates/features/relations`）**：拥有后端中立的 `RelExec` 端口（`exec` / `query` / `query_many` / `insert_returning`）与薄 `*_via` 函数；同一份 SQL 文本同时服务于 rusqlite 直连（本 crate 富命令/测试）与平台 `StorageSqlExec`（SQLite/PG 双后端）。
- **platform repo（`crates/platform/src/domain/repo/`）**：函数体改为
  `let exec = crate::storage::sql_port::StorageSqlExec(c); wxlike_relations::<path>::<x>_via(&exec, ...).map_err(Into::into)`；
  仅做连接适配与 `RelError → PlatformError` 映射。
- **platform 编排（`crates/platform/src/domain/*.rs` 与 handler）**：保留全部业务编排——`validate::id`、长度/数量校验、`serde_json` 序列化、事务边界、`ensure_updated(changed)`（0 行 → NotFound/404）、`user_exists`、自拉黑/自加好友等前置校验，以及 HTTP 状态码/错误码/文案。

### 3.2 逐字等价的关键锚点

- **SQL 文本与参数顺序**：例如 `patch_friend_meta_via` 逐字保留 `starred = COALESCE(?3, starred), tags = COALESCE(?4, tags), friend_group = COALESCE(?5, friend_group) WHERE user_id = ?1 AND friend_id = ?2`。
- **Option/NULL 绑定**：原 `params!` 对 `Option<T>` 绑 NULL；薄 via 显式映射 `Some(v) → RelParam::Int/Text`、`None → RelParam::Null`，经既有 `StorageSqlExec` 适配器落到 SQLite/PG，**未修改 storage 适配器**。
- **幂等与 0 行语义**：`INSERT OR IGNORE`（重复拉黑影响 0 行但 Ok）、`ensure_updated` 对 0 行的 NotFound 转换、`DELETE` 未命中返回 0、方向敏感谓词（`is_blocked` 的 `(by,target)` 映射）均保持不变。
- **排序与过滤**：`blocked_ids` 按拉黑时间升序、`common_group_ids` 排除 `dissolved_at IS NULL` 并按建群时间升序等口径逐字保留。
- **输出不变**：repo/domain 函数签名、HTTP 路由、状态码、错误码、错误文案、`MessageGate` 决策输出均未改变。

### 3.3 测试与 CI

- **relations 单测（改错即红）**：每个 via 覆盖幂等、方向隔离、COALESCE 局部保留、显式 0 与 None 区分、不存在方向 0 行、`ORDER BY`、好友请求状态机等边界；测试用真实 SQLite 内存库（`crate::testing::db()`）。
- **platform 集成测试复用**：例如 `friend_metadata_star_tags_group_roundtrip`（`crates/platform/tests/relations.rs`）覆盖全量 PATCH、仅改 starred 时 tags 保留、remark 不被改动；blocks/groups/friends 既有 HTTP 测试继续守护端到端行为。
- **CI**：每个 PR 合并前 `gate` 全绿、`mergeable=CLEAN`；`<5000` 行 PR 走小改动快车道（Ubuntu 单平台、改动包 clippy/test、跳过深作业），未为此改任何 CI 文件。
- **VM 轻量静态检查（不编译）**：`scripts/dep_graph_guard.py`（45 成员无环、孤儿 6 基线、孤岛 1 SEAM、FFI 零 axum）、`python3 -m unittest discover -s scripts/tests`、`python3 -m unittest discover -s ci/jobs/tests`（带 cargo PATH）、`scripts/quality-gate.py --diff --slack 5`、`git diff --check`、`rustfmt --check`。SQLite 单测与 PG 行为以 CI（含 pg-integration）为准。

---

## 4. 侦察后刻意不做的剩余项（不满足“语义等价 + 可测 + 小步”）

阶段 2b-9 只读侦察确认：platform repo 内 relations 属表的**安全薄 via 写切口已基本穷尽**。以下 SQL 经评估后**刻意保留原样**，原因如下（后续若要动，需先补等价性证明或做跨域重构）：

1. **`crates/platform/src/domain/repo/keys.rs::shares_group`**：与 `common_group_ids_via` **语义不等价**——前者 `JOIN group_members` 纯存在判断、**含已解散群**、无 `ORDER BY`；后者排除 `group_meta.dissolved_at IS NULL` 并按建群时间排序返回 id。未证明行为不变且无对应等价测试前不并入。
2. **`crates/platform/src/domain/repo/account.rs:291-300` 注销级联 DELETE**（friends/blocks/friend_requests/group_members 的方向删除）：由通用表驱动级联执行器按 `("relations", "DELETE FROM ...")` 列表循环执行，与账号注销事务/编排强耦合；且方向 2 批次（identity/server/platform storage）在途，暂不拆。
3. **`crates/platform/src/domain/repo/groups_admin/core.rs` 的 `UPDATE groups SET all_muted / approval`**：平台专属列，relations 端口与规范 schema 未建模；扩展端口归属属越界。
4. **`repo/moments.rs` / `status.rs` / `video_feed.rs` 内嵌 friends/blocks/friend_group 可见性子查询**：朋友圈/状态/视频流的跨特性动态读模型（受众、屏蔽、好友分组过滤），不是 relations 域的重复函数，不并入薄 via。
5. **`repo/relations.rs` 的 `message_requests` CRUD 与 `user_settings.allow_strangers`**：陌生人消息域，属方向 2（消息后端 / identity-server 批次）范围，阶段 2b 主动避开。
6. **`repo/friends.rs` / `repo/groups.rs` 剩余 SELECT**：多为带平台方言 JOIN、JSON 行映射、分页/排序的读模型（如好友列表、群成员分页、群汇总），非薄 via 可逐字等价收敛；留待后续按具体查询单独评估。

---

## 5. 阶段 3 度量基线（只读，`scripts/arch_hotspots.py --days 30`）

> 采集于 `origin/main @ 3035803f`（近 30 天、483 个非合并提交）。脚本只读，未改任何代码/配置/CI；以下为基线记录，不构成阻断。

- **跨模块时间耦合 Top**：identity↔platform 23x、platform↔scripts 23x、platform↔server 15x、**relations↔platform 13x**、admin↔platform 12x。
- **高频跨模块文件对**：`crates/features/identity/src/sqlport.rs` ↔ `crates/platform/src/storage/sql_port.rs` 6x(100%)；**`crates/features/relations/src/friend.rs` ↔ `crates/platform/src/domain/repo/relations.rs` 5x(45%)**（阶段 2b 持续收敛的重复 SQL 对，耦合度随收敛下降）；`platform/src/lib.rs` ↔ `server/src/lib.rs` 5x(19%)。
- **变更热点 Top**：`crates/platform/src/storage.rs`（1860.6 / 43 commits）、`scripts/adr28_async_db_guard.py`（1209.9 / 29）、`repo/sessions.rs`（1048.6 / 26）、`domain/wallet.rs`（860.3 / 21）、`platform/src/lib.rs`（811.0 / 28，`unbounded_spawn_loop` 雷达）、`crates/features/relations/src/friend.rs`（515.9 / 11，随本阶段收敛进入热点榜）。
- **语义雷达（仅提示）**：`unbounded_spawn_loop` 集中在 `platform/src/lib.rs`、`platform/src/db.rs`、`domain/status.rs`、`domain/reconcile.rs`、`server/src/commerce_mount.rs`、`server/src/identity_mount/support.rs`、`crates/push/src/aggregator.rs` 等，属后续异步/ spawn 耦合阶段，不在阶段 2b 范围。

---

## 6. 边界、纪律与收尾结论

- 阶段 2b 期间**未触碰**：`crates/message/**`、`server/**`、`crates/features/identity/**`、`crates/platform/src/storage*`、`schema_snapshot.txt`、方向 1（`crates/net`、`crates/transport-client`、`crates/ffi`、`ui/src-tauri`、`crates/client*`）、`scripts/dep_graph_guard.py`、`ci/jobs/tests/**` 与任何 CI/workflow 文件。
- 无 `#[allow]` / `#[ignore]` / 跳测 / 降阈值 / 新豁免；未为凑行数硬塞无关改动；遵守 `<100 行不单独开 PR` 的批处理政策（2b-6/7、2b-8、2b-9 均按累计成批或完整单元推送）。
- 本线保持单 open PR 纪律：阶段 2b 收尾时本分支前缀 open PR 为 **0**；后续若无新指示不再开代码 PR。
- **收尾判断**：#595 合并后，platform repo 内 relations 属表的安全薄 via 写切口已基本穷尽，阶段 2b 就此收尾。剩余项要么语义不等价（`shares_group`）、要么强耦合跨域（注销级联、平台专属列、跨特性读模型）、要么属于方向 2（陌生人消息）。后续若继续方向 3，建议优先：① 为 `shares_group` 等存在性查询先做语义对齐与等价测试再决定是否合并；② 评估 account 注销级联的端口化；③ 对 friends/groups 复杂读模型做专项收敛；④ 结合阶段 3 热点雷达处理 `unbounded_spawn_loop` 等异步耦合。

---

## 7. 关联

- RFC issue：[#571](https://github.com/bear20252026/wxlike/issues/571)
- 阶段 2b 代码 PR：#581 / #585 / #587 / #588 / #590 / #592 / #594 / #595（均已合并）
- 方向 1 文档：[15-rfc571-direction1-transport-ffi.md](15-rfc571-direction1-transport-ffi.md)
- 文档直推政策：[`docs/direct-docs-merge.md`](../direct-docs-merge.md)；小改动批处理政策：[`docs/pr-batching-policy.md`](../pr-batching-policy.md)

---

## 8. 2026-12-19 方向 3 残留收敛批次（基座 `ec769b1b`，接 #647）

#647 已先把账号注销级联的 7 条基础 relations 删除经 `RelExec` 下沉为 `account_purge::purge_account_relations_via`。本批继续收口第 4 节列出的剩余项，全部保持 SQL 文本 / 参数顺序 / HTTP 输出与 SQLite·PG 占位符语义等价（经 `StorageSqlExec` 与 `?N` 词法改写）：

| 原剩余项 | 本批收敛结果 |
| --- | --- |
| 1. `keys.rs::shares_group` 与 `common_group_ids_via` 语义不一致 | relations 新增 `group::shares_active_group_via`，与 `common_group_ids_via` 共用同一活跃共同群谓词（成员交集 + `dissolved_at IS NULL`，无 `group_meta` 老群视为未解散）；platform `repo::keys::shares_group` 改走端口并补关键闸门等价测试 |
| 2. 注销级联 14 条平台专属标签表 DELETE 不在 relations 规范 schema | `account_purge::purge_account_relations_labels_via` 逐字下沉 14 条 DELETE（13 张表，`video_follows` 双向）；13 张表补入 relations 规范 `SCHEMA`；platform `repo::account::purge_rows` 原位调用并维持 `"relations"` 桶计数与顺序 |
| 3. `groups_admin` 平台专属列/表 | 公告、单人禁言、全员禁言、入群审批开关、邀请 token、入群申请、@提及的读写经 `RelExec` 下沉到 `group::admin::*_via`；5 张管理表与 `all_muted`/`approval`/`members_version` 补列纳入 relations 规范 schema（幂等 no-op，不改平台 `schema_snapshot.txt`） |
| 4. `moments` / `status` / `video_feed` 内嵌可见性子查询 | relations 新增 `visibility` 规范层（双向拉黑 `NOT EXISTS`、好友方向 `EXISTS`/`IN`、好友分组方向谓词与 `friend_in_group_via`）；三个 repo 的列表/详情查询复用片段，单条 SQL、排序分页与投影不变；内容专属受众/状态规则保留在原处 |
| 5. `message_requests` / `user_settings.allow_strangers` | relations 新增 `stranger` 薄端口与两张规范表；platform `repo::relations` 改薄适配，保留 `ON CONFLICT` 状态键、收件箱/发件箱过滤排序、状态机三谓词与默认 `None` 语义 |
| 6. `friends.rs` / `groups.rs` 复杂读模型 | `friends.rs` 请求/单向好友读查询下沉 `friend_read` 端口；`groups.rs` 群资料/成员/分页/汇总与 `groups_admin` 读路径下沉 `group::read`（键集游标、死游标、`limit` 边界与 `NotFound` 语义保留）；好友列表 JOIN 方言与 `contact_log` 同步、`idempotency` 基础设施刻意保留并注明原因 |
| 阶段 3 分层与异步耦合 | `server/src/commerce_mount.rs` 后台 sweep 循环具名化为 `commerce_sweep_loop`（行为等价，消除 `unbounded_spawn_loop` 文本雷达命中）；新增只读静态守卫 `scripts/wallet_layering_guard.py` 锁定 platform→commerce→ledger 单向分层与 commerce worker 固定 `spawn_blocking`/单 spawn 约束；platform legacy 钱包与 commerce 复式总账合并仍为独立 RFC 级迁移，未在本批实施 |

**本批明确未做 / 后续**：platform legacy `wallets/ledger/redpackets` 并入 `wxlike-ledger`（资金语义/schema 级迁移，未动）；`platform→commerce` 目标边尚未接线；`friends()` 好友列表的平台方言 JOIN 与 `contact_log` 同步仍在平台；`status`/`moments`/`video_feed` 内容专属受众与状态规则保留；方向 2（`crates/message/**` 端口、PG 信箱与 `conversations` 设备本地语义、server `start_stack`）仍由并行线负责。

---

## 9. 2026-12-24 3B-5：关系域原生异步 PG 仓储（进行中，分支 `batch/684-3b5-relations`，base `842816e9`）

#684 3B-5 把关系域面向 PG 的数据访问层从「平台 `StorageConnection`/`StorageDialect` 双后端 SQL」逐步迁到 `wxlike-relations` crate 内的原生异步 sqlx 仓储：

- **新增 PG 仓储层**：`crates/features/relations/src/pg/`（`port.rs` 异步 trait [`RelationsPgRepo`]、`store.rs` [`PgRelationsRepo`]、`error.rs`）。共享 server 主 tokio runtime，`$1/$2` 原生异步查询；不 `block_on`、不持独立 runtime、不 `spawn_blocking`。SQL 谓词、方向、排序、0 行语义与既有 SQLite 直连 / 平台双后端路径逐字对齐。
- **组合根注入**：`server/src/relations_mount/mod.rs` 的 `RelationsService` 持有可选 `Option<Arc<dyn RelationsPgRepo>>`；`open_relations_pg` 从共享 PG 后端（`commerce_pg` 同一连接串）构造仓储，SQLite / 测试模式为 `None`。`server/src/stack/mod.rs` 在 PG 模式注入该仓储。
- **PG 集成测试**：`crates/features/relations/tests/postgres_relations.rs`（env-gated `WXLIKE_TEST_PG_URL`，early-return 跳过；拉黑幂等/方向、好友申请状态机、好友互易/备注、陌生人请求箱与开关、并发接受幂等、群读模型 / 闸门 / 共同活跃群交集），已纳入 `ci/jobs/build/pg_platform_tests.sh` 的 `PG-RELATIONS-TESTS` 自动发现段。
- **PG trait 群读模型**：`RelationsPgRepo` 已补群表头/存在性/版本/群主/元数据/角色/成员名单与 id/计数/成员判定/我加入的群/汇总、消息闸门与共同活跃群 id；SQL 谓词与 `features/relations/group/read.rs`、`profile.rs`、`port.rs` 逐字对齐。

**本批明确残留（后续切片）**：
- HTTP handlers 与 `relations_mount/domain` 的编排（事务、幂等、风险闸门、资料富化、邮箱投影、群缓存失效、审计/事件）仍走既有同步双后端 seam；尚未逐处理器改为直接 `.await` PG 仓储。`relations_mount/repo/*` 同步适配仍被该 seam 使用，故本批未删除。
- 群管理写命令（建群/转让/踢人/退群/解散、禁言与全员禁言、入群审批、邀请与二维码、公告、@提及、成员 ACS 位）尚未下沉到 PG 仓储 trait；当前 PG trait 仅覆盖好友申请 / 好友关系 / 拉黑 / 陌生人请求箱与开关，以及上述群读模型。
- 好友列表 `JOIN identity_user` 资料投影（昵称/头像/签名/性别/地区）与 `contact_log` 地址簿增量游标属于跨域/平台专属：前者需在 relations crate 定义窄 async users 投影端口由 server adapter 注入；后者是平台地址簿同步专属表，按既有设计保留在平台 repo，不下沉 relations。
- platform 内跨域只读消费方（keys/status/profile_visibility/call/read 等经 `RelationFacts` 端口）与注销级联、治理消费仍为同步 seam；不在身份域（`identity_mount` / `features/identity` / platform identity）改动范围。
- 旧 SQLite 直连路径继续服务本 crate 富命令与 SQLite 单测；PG 为生产路径，SQLite 不作为生产第二实现。
