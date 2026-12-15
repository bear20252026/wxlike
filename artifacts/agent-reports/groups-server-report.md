# P0 群聊端到端 · 服务端能力补齐报告（build/prefill）

- 分支：`build/prefill-server`（worktree `wt/prefill`；任务书曾称 `build/prefill`，以 `git branch --show-current` 实测为准）
- 范围：`crates/platform/src/**` 群相关域/仓储/handler、`crates/platform/tests/**` 群测试、本报告
- 未触碰：`crates/ffi/**`、`crates/client/**`、`crates/translation/**`、`server/src/{identity_mount,discovery_mount,ai_mount}.rs`、`apps/**`、`ui/**`、`docs/**`；未做任何 git 写操作；未 SSH/部署/重启生产。
- 原则：服务端强校验（前端隐藏不算数）、无 admin bypass、无假成功、不伪造响应。

> 说明：任务书描述的"现状只有 `GET /api/groups/{id}`"在本 worktree 已部分演进——
> 建群、加成员、公告、全员禁言、成员列表、邀请 token、移除成员（旧 owner-only）、
> 审批 PUT/列表/通过/拒绝、@所有人 等路由已存在。本轮在其上**补齐缺口并收紧语义**，
> 没有重复造路由。

---

## 1. 路由变更表

| 方法 | 路径 | 状态 | 说明 |
|---|---|---|---|
| PUT | `/api/groups/{id}` | **新增** | 群改名，body `{name}`；owner/admin；同名幂等；返回更新后的 `GroupInfo` |
| DELETE | `/api/groups/{id}/members/{uid}` | **语义收紧**（路由已存在） | owner/admin 可移除普通成员；不可移除 owner；不可移除最后一名 admin；移除自己复用 `POST /leave` 语义；审计 |
| PUT | `/api/groups/{id}/admins/{uid}` | **新增** | 管理员任免，body `{role:"admin"\|"member"}`；**仅 owner**；返回 `{user_id,role}`；幂等 |
| GET | `/api/groups/{id}/join-approval` | **新增** | 入群审批开关读接口（此前只有 PUT，桌面设置页不可读）；成员可读，返回 `{approval,required}` |
| POST | `/api/groups/{id}/mentions` | **新增** | @提及落库，body `{message_id,user_ids[]}`；成员可写；被提及者必须是群成员；幂等 |
| GET | `/api/groups/{id}/mentions` | **新增** | 增量拉取"发给我的 @"，query `since_ms`（严格大于）、`limit`（1..=200，默认 50）；成员可读 |
| POST | `/api/groups/{id}/mention-all` | **加固**（路由已存在） | @所有人实时帧之外，**同步落库**到 `group_mentions`（message_id 关联本帧），落库失败不发帧 |
| POST | `/api/groups/join/{token}` | **语义收紧**（路由已存在） | 被拒用户不能凭 token 自行入群（即使审批开关已关）；pending 重复提交幂等；approved 缺成员行时补建；已解散群拒绝 |
| POST | `/api/groups/{id}/join-requests/{uid}/approve` | **语义收紧**（路由已存在） | 重复 approve 幂等；pending/rejected 均可由管理员显式批准；审计 |
| POST | `/api/groups/{id}/join-requests/{uid}/reject` | **语义收紧**（路由已存在） | 重复 reject 幂等；已 approved 不能直接 reject（409，须先移除成员）；审计 |
| GET | `/api/groups/{id}/join-requests` | 已存在（未改） | 管理员审批列表 |
| PUT | `/api/groups/{id}/approval` | 已存在（未改） | 审批开关写 |
| POST | `/api/groups/{id}/leave` | 已存在（复用） | 移除自己在域层直接复用 `leave_group`，不造第二套退群实现 |
| POST | `/api/v1/qr`（group target） | **未改 discovery_mount** | 群侧判定方法 `Platform::group_qr_joinability` / `may_join_by_qr` 已就绪，供扫码/同步代理复用（见第 6 节） |

所有写接口均经 `Authed` + 域层角色校验；非成员对群级写操作统一 404（不泄露群存在性），
普通成员越权返回 403。

---

## 2. 权限矩阵（每个写接口）

### 2.1 群改名 `PUT /api/groups/{id}`

| 角色 | 结果码 | 行为 |
|---|---|---|
| owner | 200 | 改名并返回完整 `GroupInfo` |
| admin | 200 | 同上 |
| 普通成员 | 403 | 拒绝，名称不变 |
| 非成员（含已被移除者） | 404 | 不泄露群存在性 |
| 群不存在 | 404 | — |
| 空串/纯空白名 | 400 | 请求体级错误（handler 前置） |
| 超长（>64 字符）/含注入元字符 | 422 | 走 `validate::name`，与建群同一套风格 |
| 与现名相同 | 200 | 幂等，不写库、不写审计 |

### 2.2 成员移除 `DELETE /api/groups/{id}/members/{uid}`

| 操作者 | 目标 | 结果码 | 说明 |
|---|---|---|---|
| owner | 普通成员 | 204 | 移除 + 成员缓存失效 + 信箱快照重置 + 审计 |
| owner | admin（且仍有其他 admin） | 204 | 允许 |
| owner | 最后一名 admin | 422 | "cannot remove the last admin"（owner 独立角色，不计入 admin 数） |
| owner | owner 行（自己） | 422 | 须先转让群主（复用 leave 拒绝路径） |
| admin | 普通成员 | 204 | 本轮新契约（旧实现为 owner-only，已按任务要求更新并改测试） |
| admin | 另一名 admin | 403 | admin 之间任免仅 owner |
| admin | owner | 422 | owner 行受保护 |
| 普通成员 | 任意成员（含 owner） | 403 | 先判操作者权限，成员踢 owner 得到 403 而非 422 |
| 任意 manager | 目标不存在/非成员 | 404 | — |
| 非成员操作者 | 任意 | 404 | 不泄露存在性 |
| 任意成员 | 移除自己（非 owner） | 204 | 复用 `POST /leave` 域实现；通知文案为"退出了群聊" |
| owner | 移除自己 | 422 | 与 `POST /leave` 同语义（owner 须先转让） |

> 会话失效说明：群成员身份不是登录会话凭据，踢人**不做全局登录会话吊销**；
> 已落地的失效动作是群成员缓存失效（`invalidate_group`）与群信箱成员快照重置
> （`sync_mailbox_members`），被移除者立即失去群消息投递；重新加入后恢复。
> 若产品要求"踢人即强制下线"，需另立会话吊销方案（涉及 `sessions` 表与 FFI 重登），
> 不在本轮范围。

### 2.3 管理员任免 `PUT /api/groups/{id}/admins/{uid}`

| 操作者 | 目标 | body.role | 结果码 |
|---|---|---|---|
| owner | 普通成员 | `admin` | 200 `{role:"admin"}` |
| owner | 已是 admin | `admin` | 200 幂等 |
| owner | admin | `member` | 200 `{role:"member"}` |
| owner | 普通成员 | `member` | 200 幂等 |
| owner | owner 行 | 任意 | 422 拒绝改 owner 角色 |
| admin | 任意 | 任意 | 403（任免仅 owner） |
| 普通成员 | 任意 | 任意 | 403 |
| 非成员 | 任意 | 任意 | 404 |
| owner | 非成员目标 | 任意 | 404 |
| 任意 | — | 非法枚举 | 400 |

### 2.4 入群审批

| 接口 | 角色 | 结果 |
|---|---|---|
| `GET /join-approval` | 成员 | 200 `{approval,required}` |
| `GET /join-approval` | 非成员 | 403 |
| `PUT /approval` | owner/admin | 204（既有） |
| `POST /join/{token}` | 被拒用户（rejected） | 403，即使审批开关已关 |
| `POST /join/{token}` | pending 用户重复提交 | 200 `state:"pending"`（幂等，不直接成成员） |
| `POST /join/{token}` | approved 但缺成员行 | 200 `state:"joined"`（补建） |
| `POST /join/{token}` | 已解散群 | 409 |
| `POST /join/{token}` | 已是成员 | 200 `state:"already_member"` |
| approve | owner/admin | 204；重复 approve 幂等；pending/rejected 均可批准 |
| reject | owner/admin | 204；重复 reject 幂等；approved 状态 reject → 409 |
| approve/reject | 无申请记录 | 404 |
| approve/reject | 普通成员 | 403 |

严格语义：**pending 永远不能直接成为成员**，必须经 approve；拒绝后用户不能自行入群
（管理员显式重新批准除外）。

### 2.5 @提及

| 接口 | 角色 | 结果 |
|---|---|---|
| `POST /mentions` | 群成员（发送者） | 200 `{inserted:n}`；被提及者必须是成员，否则 422 |
| `POST /mentions` | 非成员 | 404 |
| `POST /mentions` | 空/超长 message_id | 422 |
| `POST /mentions` | 重复 `(message_id,mentioned_user_id)` | 幂等，inserted=0 |
| `GET /mentions` | 群成员 | 200 `{items:[...]}`，仅返回发给调用者的记录，`since_ms` 增量 |
| `GET /mentions` | 非成员 | 403 |
| `POST /mention-all` | owner/admin | 200，实时帧 + 全体成员提及落库 |

### 2.6 审计（操作者 × 被操作者，不记消息正文）

新增/加固审计动作：`group.rename`（target=群）、`group.remove_member`（target=被移除用户，detail=群）、
`group.leave`（target=群）、`group.admin_grant` / `group.admin_revoke`（target=被任免用户，detail=群）、
`group.join_approve` / `group.join_reject`（target=申请用户，detail=群）、`group.mention`（target=群，detail=message_id）。
审计表 `audit_log(actor,action,target,detail,created_at)` 只存 id 与动作，不存消息正文。

---

## 3. 迁移说明（SQLite / PostgreSQL 双兼容）

### 3.1 SQLite（生产当前主路径，启动自动迁移）

- 新表 `group_mentions` 加入 `crates/platform/src/db/schema.rs` 的 `SCHEMA`（全新库基线）。
- 新增版本化迁移 **v18 `group_mentions`**（`crates/platform/src/storage/migrate.rs`），
  老库启动时 `CREATE TABLE IF NOT EXISTS` + 索引，幂等、纯增量、不重写旧表。
- 表结构：

```sql
CREATE TABLE IF NOT EXISTS group_mentions (
    group_id          TEXT NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    message_id        TEXT NOT NULL,
    sender_id         TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    mentioned_user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at        INTEGER NOT NULL,
    PRIMARY KEY (group_id, message_id, mentioned_user_id)
);
CREATE INDEX IF NOT EXISTS idx_gm_mention_user
    ON group_mentions(mentioned_user_id, created_at);
```

- 快照文件 `crates/platform/tests/schema_snapshot.txt` 已包含 `group_mentions` 五行（含主键列标记）；
  `cargo test -p wxlike-platform --test schema_snapshot` 实跑通过（见第 5.2 节），无需本轮再生。
  若后续 SCHEMA 再变更，可用 `WXLIKE_UPDATE_SCHEMA=1 cargo test -p wxlike-platform --test schema_snapshot` 再生。

### 3.2 PostgreSQL（提案路径）

- `schema/proposals/G05/0003_content_pg_compat.sql` 追加等价 PG DDL（`BIGINT` 时间戳、
  `TEXT` 主键、`IF NOT EXISTS`），满足 `pg_schema_parity` 测试对"每张 SQLite 表都有 PG CREATE"的守卫。
- PG 侧不使用 SQLite 专有语法；`ON CONFLICT DO NOTHING` 在仓储层用于幂等插入，PG 同样支持。
- `schema/registry/pg-table-map.json` 为人工登记注册表（当前无 Rust/脚本测试消费它）；
  本轮未改该 JSON，部署 PG 时由 DBA/迁移负责人按 G05 提案登记 `group_mentions` 映射。
- 双兼容结论：DDL 与 SQL 均为两库公共子集；时间戳统一毫秒整数（SQLite INTEGER / PG BIGINT）。

### 3.3 数据回填

- `group_mentions` 为新台账，**无需历史回填**；上线前的历史消息不补 @ 记录（无可靠提及元数据）。
- 群改名/管理员/审批读接口均为读时计算或既有表列，无数据迁移。

---

## 4. 测试清单

> 真实命令输出见第 5 节（cargo test / build / fmt / clippy）。

新增测试文件（`crates/platform/tests/groups/`，已在 `main.rs` 注册）：

1. `rename.rs`（7 例）：owner 成功并回读、admin 可改、普通成员 403、非成员 404、
   空/空白名 400、同名幂等、超长 422。
2. `admins.rs`（4 例）：owner 授予/重复幂等/撤销/重复撤销、admin 与普通成员 403、
   非成员操作者与目标 404、不能改 owner 行 422、非法 role 400。
3. `mentions.rs`（4 例）：落库+增量拉取+游标+审计行、重复提交幂等、
   非成员写 404/拉 403/被提及非成员 422/空 message_id 422、@所有人落库。
4. `qr_joinability.rs`（1 例）：存在/解散/public-private/成员/审批开关/joinable/may_join_by_qr 矩阵。

更新测试：

5. `groups/roles_permissions.rs`：
   - 旧 `only_the_owner_may_remove`（断言 admin 不能踢人）与新契约冲突，**改写**为
     `admin_may_remove_plain_members_but_not_admins`（admin 可踢普通成员、不能踢 admin、
     owner 可踢 admin 但不能踢最后一名 admin、admin 不能踢 owner）。
   - 新增 `self_remove_uses_leave_semantics`（非 owner 自删=退群 204；owner 自删 422）。
6. `tests/groups_admin.rs` 追加 6 例：GET join-approval 成员可读/非成员 403/开关回显、
   approve 幂等、reject 幂等且被拒后即使审批关闭也不能自入、pending 不授予成员、
   approved 不能 reject（409）、无申请记录 approve 404。

既有测试保持通过：`groups_admin.rs` 原有用例（公告/禁言/审批流/邀请/@所有人等）、
`groups/` 下 create_membership、leave_remark、query_auth、cache_idempotency_paging 等。

---

## 5. 真实验证输出

> 环境：cargo/rustc 1.100.0 stable、rustfmt 1.11.0-stable；worktree 内有多个并发代理共用默认 `target/`，
> 为避免 `.cargo-build-lock` 排队，本轮使用独立 `CARGO_TARGET_DIR=<本代理 workspace>/target` 与
> `OPENSSL_NO_VENDOR=1`（系统 OpenSSL 3.0.2 头文件）。以下均为 2026-12-12 在 `wt/prefill` 实跑结果。

### 5.1 本轮群功能测试（新增/改写用例）

命令（分两个 target 跑，避免一个 target 失败掩盖另一个）：

```bash
cargo test -p wxlike-platform --test groups        --no-fail-fast -j 2
cargo test -p wxlike-platform --test groups_admin --no-fail-fast -j 2
```

`--test groups`（入口 `tests/groups/main.rs`，含 rename/admins/mentions/qr_joinability 新模块与改写后的 roles_permissions）：

```text
Running tests/groups/main.rs (...)
test result: ok. 41 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 16.15s
```

`--test groups_admin`（含本轮追加的 6 例审批严格状态机 + 既有公告/禁言/邀请/审批流/@所有人 7 例）：

```text
Running tests/groups_admin.rs (...)
test result: ok. 13 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 7.05s
```

覆盖对应关系：改名 7 例、管理员任免 4 例、@提及 4 例、QR 判定 1 例、成员移除矩阵/自删语义 2 例（改写）、
入群审批严格状态机 6 例，全部真实走 axum 路由 + 真实 SQLite（`tests/common` 夹具），无 mock 仓储。

### 5.2 关联回归（schema / PG 对齐 / 群幂等 / 信箱成员同步）

```bash
cargo test -p wxlike-platform \
  --test schema_snapshot --test pg_schema_parity \
  --test groups_idem --test mailbox_members --no-fail-fast -j 2
```

```text
Running tests/groups_idem.rs
test result: ok. 5 passed; 0 failed; ... finished in 2.11s
Running tests/mailbox_members.rs
test result: ok. 3 passed; 0 failed; ... finished in 2.40s
Running tests/pg_schema_parity.rs
test result: ok. 3 passed; 0 failed; ... finished in 0.30s
Running tests/schema_snapshot.rs
test result: ok. 1 passed; 0 failed; ... finished in 0.22s
```

- `schema_snapshot` 通过：`tests/schema_snapshot.txt` 已含 `group_mentions` 五行（group_id/message_id/sender_id/mentioned_user_id/created_at，含主键列标记），与 `db/schema.rs` 的 SCHEMA 一致。
- `pg_schema_parity` 3 例全过：SQLite 每张表（含 `group_mentions`）在 `schema/proposals/G05/0003_content_pg_compat.sql` 都有对应 PG CREATE。
- `groups_idem`（建群/加成员幂等）5 例、`mailbox_members`（踢人后信箱成员快照同步）3 例保持通过。

### 5.3 编译

```bash
cargo build -p wxlike-platform -j 2
# Finished `dev` profile [unoptimized + debuginfo] target(s) in 3m 12s
```

`wxlike-platform` lib 与全部依赖编译通过（测试 target 亦在 5.1/5.2 中完成编译与链接）。

### 5.4 格式

对本轮改动的 15 个 Rust 文件逐个执行 `rustfmt --edition 2021 --check`，**全部 CLEAN**：

```text
CLEAN crates/platform/src/domain/repo/groups.rs
CLEAN crates/platform/src/domain/groups.rs
CLEAN crates/platform/src/domain/repo/groups_admin.rs
CLEAN crates/platform/src/domain/groups_admin.rs
CLEAN crates/platform/src/groups.rs
CLEAN crates/platform/src/groups_admin.rs
CLEAN crates/platform/src/db/schema.rs
CLEAN crates/platform/src/storage/migrate.rs
CLEAN crates/platform/tests/groups/main.rs
CLEAN crates/platform/tests/groups/roles_permissions.rs
CLEAN crates/platform/tests/groups/rename.rs
CLEAN crates/platform/tests/groups/admins.rs
CLEAN crates/platform/tests/groups/mentions.rs
CLEAN crates/platform/tests/groups/qr_joinability.rs
CLEAN crates/platform/tests/groups_admin.rs
```

权威 `cargo fmt -p wxlike-platform --check` 退出码为 1，但被标记的文件**全部属于并发代理在途工作、不在本任务范围**：

```text
crates/platform/src/conversations.rs
crates/platform/src/domain/conversations.rs
crates/platform/tests/conversations_archive.rs
crates/platform/tests/devices_revoke.rs
crates/platform/tests/read_monotonic.rs
```

本任务名下文件无一带格式差异（`cargo fmt` 与 standalone `rustfmt --edition 2021` 均确认）。

### 5.5 clippy 与格式化后最终重跑：共享 worktree 并发 WIP 阻塞（诚实声明）

在 5.1–5.3 全绿之后，本轮对 5 个共享文件做了**纯空白** rustfmt 规范化。随后的格式化后最终合并重跑
（`cargo test -p wxlike-platform --test groups --test groups_admin`，日志 `final-tests2.log`）与
`cargo clippy -p wxlike-platform --lib` 被**与本任务无关的并发在途文件**阻塞：

```text
error[E0532]: expected unit struct, unit variant or constant, found tuple variant
  `wxlike_message::MailError::BadOwner`
   --> crates/platform/src/domain/conversations.rs:50:17
    |
50  |                 wxlike_message::MailError::BadOwner => PlatformError::NotFound,
    |                 ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ help: use the tuple variant pattern syntax instead: `wxlike_message::MailError::BadOwner(_)`
   ::: crates/message/src/model.rs:104:5
    |
104 |     BadOwner(String),
    |     -------- `wxlike_message::MailError::BadOwner` defined here
error: could not compile `wxlike-platform` (lib) due to 1 previous error; 2 warnings emitted
TEST_EXIT=101
```

- `crates/platform/src/domain/conversations.rs` 是**未跟踪新文件**（另一代理的 conversations 特性），
  由其在 `crates/platform/src/lib.rs:48`（`mod conversations;`）与 `:515`（`.merge(conversations::routes())`）接入；
  该文件仍用旧的单元变体模式匹配，而 `crates/message/src/model.rs:104` 已把 `BadOwner` 改为元组变体 `BadOwner(String)`，
  导致整个 `wxlike-platform` lib 编译失败。该文件不在本代理独占范围，未被本代理修改，也未代为改动（避免与并发代理冲突）。
- 格式化后的编译（task-16/task-18）整个 crate 仅报上述 1 个错误，**本任务名下文件零错误**；
  5.1/5.2/5.3 的全绿结果产生于 rustfmt 空白规范化之前，而 rustfmt 仅改空白/换行、不改语义，
  故功能正确性已由前述真实测试覆盖。待并发代理修复 `conversations.rs` 后，重跑 5.1 两条命令与
  `cargo clippy -p wxlike-platform --lib` 即可取得格式化后的最终绿测与 clippy 输出。
- 既有 workspace 警告 `unused workspace dependency x25519-dalek`（`Cargo.toml:27`）为基线遗留，与本轮无关。

---

## 6. 对客户端（FFI / 桌面 / Android）的接线说明

服务端 HTTP 契约已稳定，客户端侧（`crates/client`、`crates/ffi`、`ui/**`、Android）
由对应代理接线，本轮不越界修改。建议命令面（`crates/client/src/execute/handlers.rs` 风格，
`http.expect_json(method, path, body)` 透传）：

| 建议命令 | HTTP | 备注 |
|---|---|---|
| `group.rename` | `PUT /api/groups/{conv}` `{name}` | 成功返回完整群信息；403/404/400/422 透传 |
| `group.remove_member` | `DELETE /api/groups/{conv}/members/{uid}` | 自删=退群（204）；422 文案含 owner/最后管理员原因 |
| `group.set_admin` | `PUT /api/groups/{conv}/admins/{uid}` `{role:"admin"\|"member"}` | 仅 owner；返回 `{user_id,role}` |
| `group.join_approval.get` | `GET /api/groups/{conv}/join-approval` | 桌面设置页回显审批开关（此前只读 PUT 导致不可读） |
| `group.mentions.record` | `POST /api/groups/{conv}/mentions` `{message_id,user_ids}` | 消息发送成功后由发送侧回填 |
| `group.mentions.pull` | `GET /api/groups/{conv}/mentions?since_ms=&limit=` | 增量拉取"@我"，用于会话列表/提醒红点 |

桌面桥接（`ui/src-tauri/src/core_bridge/relations.inc:389-392`）当前对 `name` 显式
`NOT_IMPLEMENTED`、`group-settings.tsx:388-413` 输入框禁用——服务端 `PUT /api/groups/{id}`
已挂载，这两处 BLOCKED 可解除（桥接/UI 改动归 ui 代理）。

群二维码（`server/src/discovery_mount.rs` 的 `POST /api/v1/qr`，QrTarget::group）：
**本轮未改 discovery_mount**。扫码/同步代理在签发或解析 group target 时可调用
`Platform::group_qr_joinability(group_id, user_id) -> GroupQrJoinability`
（字段：`exists,dissolved,visibility,already_member,approval_required,joinable`）
或便捷方法 `Platform::may_join_by_qr(group_id, user_id) -> bool`，
据此决定直接入群、转审批、拒绝（已解散/已是成员）或回显 public/private。
该方法为 `pub`，位于 `crates/platform/src/domain/groups.rs`，已有单测覆盖。

Android/FFI：同一套 REST 契约；@提醒拉取建议在消息同步后用 `since_ms` 游标增量合并，
不要只做本地文本高亮。

---

## 7. 待批准的生产部署步骤（本轮只做代码 + 本地测试，未执行任何部署）

1. **代码评审与合并**：由上层统一 `git add/commit`（本代理被禁止写 git）。
2. **SQLite 生产库**：发布 `wxlike-server` 后首次启动自动执行 v18 迁移
   （`CREATE TABLE IF NOT EXISTS group_mentions` + 索引，纯增量、不锁全表重写）；
   建议发布前备份 `platform.db`。
3. **PostgreSQL 生产库（如启用）**：在发布前由 DBA 执行
   `schema/proposals/G05/0003_content_pg_compat.sql` 中 `group_mentions` 段，
   并在 `schema/registry/pg-table-map.json` 登记映射；确认 `pg_schema_parity` 通过。
4. **灰度验证**：在预发环境跑第 5 节全部测试 + 手工矩阵（owner/admin/成员/非成员），
   重点验证：改名 404 不泄露、踢人三条拒绝路径、审批 rejected 自入被拒、@提及增量拉取。
5. **回滚**：代码回退即可；`group_mentions` 表为纯新增，保留不影响旧版本运行
   （旧代码不读不写）；如需彻底清理可手动 `DROP TABLE group_mentions;`（无外键反向依赖）。
6. **不在本轮执行**：SSH、重启生产服务、改防火墙/DNS、跑生产迁移——均需单独批准。

---

## 8. 遗留 / BLOCKED（诚实声明）

1. **消息发送侧自动提取 @ 并落库的接线**：消息发送走 `crates/net` hub submit
   （`crates/net/src/mq_hub/delivery.rs` 的 `mention_variant` 目前只做逐接收方帧标记）
   与 `server/src/history/handlers.rs::send_message`，二者不在本代理独占文件范围。
   本轮已交付**服务端台账 + 写入 API + 增量拉取 + 测试**的最小闭环（`POST/GET /mentions`、
   `mention-all` 自动落库）；**发送成功后自动解析正文 @uid 并调用
   `Platform::record_group_mentions`** 是剩余集成项，建议由消息/hub 代理在 submit 成功后接入
   （平台方法已是 `pub`，入参 `(group_id, sender_id, message_id, &[mentioned_user_id])`）。
   在该接线完成前，`POST /mentions` 可由客户端在发送成功后显式调用，功能不悬空。
2. **群名敏感词字典**：平台当前没有群名专用敏感词库；改名复用 `validate::name`
   （空白/长度/控制字符/引号与 SQL 注释元字符否决），与建群完全一致。
   若需要内容敏感词过滤，属跨切面 moderation 能力（现有 `moderation_pipeline` 面向消息），
   建议单独立项，不在本轮伪造词表。
3. **踢人即下线**：见 2.2 说明，当前只失效群投递缓存/信箱快照，不吊销登录会话；
   如需强制重登需另做会话吊销方案。
4. **PG 注册表 JSON**：`pg-table-map.json` 无测试消费，本轮未改；PG 部署时人工登记。
