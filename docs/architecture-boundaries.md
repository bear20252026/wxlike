# 架构边界说明：新旧并存的四处事实（2026-12-03）

> 本文只写**当前代码里真实存在的边界**，每条都给出 `路径::符号` 供 grep 复核。
> 它是"边界地图"，**不是完成度声明**：标 `open` / `PARTIAL` / `未完成` 的部分不得被读成已交付。
> 历史审计快照在 [`archive/`](archive/)（冻结，不代表现状）；质量总账见 [`code-quality-audit.md`](code-quality-audit.md)，
> UI 进度单一权威源是 `scripts/progress_snapshot.py`，集成请求台账见 [`../integration-requests/README.md`](../integration-requests/README.md)。
>
> 复核命令（仓库根，先 `export PATH="$HOME/.cargo/bin:$PATH"`）：
>
> ```bash
> python3 scripts/progress_snapshot.py            # UI v2 101 卡当前状态
> python3 scripts/quality-gate.py --explain        # 质量门禁口径
> python3 -m unittest ci.jobs.tests.test_docs_truth
> python3 ci/jobs/audit/check_integration_requests.py
> ```

## 0. 总览

| 边界 | 现行形态 | 状态 | 关键锚点 |
| --- | --- | --- | --- |
| ① storage 端口化 | `Storage`/`StorageConnection` 端口 + SQLite/PG 双后端脚手架 | **迁移进行中，G00-04-PG 仍 open** | `crates/platform/src/storage.rs`、`crates/platform/src/db.rs` |
| ② UI v2 | `apps/desktop-web` + Tauri 宿主 `core_dispatch` | **未完成**：101 卡 = 35 LANDED / 53 PARTIAL / 1 SEAM / 12 RETIRED | `apps/desktop-web/src/shell/`、`ui/src-tauri/src/commands.rs` |
| ③ 管理面 admin | **adminx 是现行管理面**（#683 起嵌入 `wxlike-server` 进程，独立回环监听器 `127.0.0.1:8090`，不并入公网 router） | 现行可用；独立 admin 容器/镜像已退场，`wxlike-admin` crate 二进制保留为嵌入式实现/本地调试入口 | `server/src/admin_mount.rs`、`crates/admin/src/bin/wxlike_admin.rs`、[`adminx.md`](adminx.md) |
| ④ SQLite/PG 双栈 | 同一端口两套方言；SQLite 为主路径，PG 脚手架 + schema 校验 | **PG 割接未完成**，SQLite-only 链按受控错误处理 | `StorageProfile`、`Db::lock`、`StorageSqlExec` |

> ① 与 ④ 是同一存储迁移的两面：① 讲"端口化迁了多少、怎么迁"，④ 讲"两套栈各自支持什么、失败时什么语义"。

---

## 1. 边界一：storage 端口化（SQLite → 可插拔存储）

### 1.1 已迁移范围（事实）

- 质量总账 [`code-quality-audit.md`](code-quality-audit.md) 第六节记录：存储端口本波从
  **6 个 repo、20 个函数扩到 32 个 repo、353 个函数**（`docs/code-quality-audit.md` 约 715 行）。
- 批次细节见 [`g00-04-storage-port.md`](g00-04-storage-port.md)：
  - 2026-11-24 批次 14：26 个旧 repo 从裸 `conn.sqlite()?` 切到通用端口（`notes/status/friends/...` 等），
    `Db` 可按 `StorageProfile::Postgres` 打开，`Db::lock()` 改为 `Result`。
  - 2026-11-25 批次 15：`favorites/inbox/communities/recovery` 切到 `StorageConnection`，
    `users/sessions` 经 `BackendUsersRepo`/`BackendSessionsRepo` 按后端选择 SQLite/PG 实现。

### 1.2 端口契约（代码锚点）

- `crates/platform/src/storage.rs::StorageProfile`：`Sqlite { path }` / `Postgres { url }`，
  `StorageProfile::from_env` / `parse` 从 `WXLIKE_STORAGE`、`WXLIKE_PG_URL`、`WXLIKE_DB` 解析；
  `StorageProfile::dialect` 返回 `StorageDialect`。
- `crates/platform/src/storage.rs::StorageDialect`：`Sqlite` / `Postgres`，占位符分别为 `?N` / `$N`。
- `crates/platform/src/storage.rs::Storage`（trait）：`dialect()` / `health()` / `acquire()`。
- `crates/platform/src/storage.rs::StorageConnection`：`Sqlite` / `SqliteTx` / `Postgres` / `PostgresTx`
  四种句柄；`StorageConnection::dialect`、`StorageConnection::sqlite_borrow`。
- `crates/platform/src/storage.rs::SqliteStorage`：SQLite 连接、pragma、慢查询、迁移；
  `SqliteStorage::open`、`SqliteStorage::lock`、`SqliteStorage::blocking`。
- `crates/platform/src/storage.rs::PgStorage`：PG 池 + 打开即校验 schema；
  `PgStorage::open`、`PgStorage::pool`、`PgStorage::with_tx`；
  `crates/platform/src/storage.rs::PostgresPool::require_objects` / `require_columns`。
- `crates/platform/src/db.rs::Db`：平台侧句柄，`Db::open` / `Db::open_profile`、
  `Db::acquire`、`Db::with_tx`、`Db::lock`、`Db::blocking`、`Db::postgres_pool`；
  内部 `DbStorage::{Sqlite, Postgres(Arc<PgStorage>)}`。
- `crates/platform/src/storage/port.rs`：`Param` / `Params` / `StorageRow` / `StorageStatement`
  等端口 SQL 抽象（`?N` 由 `pg_sql()` 翻成 `$N`）。
- `crates/platform/src/storage/sql_port.rs::StorageSqlExec`：把 `&StorageConnection` 适配成
  identity/relations 域的 `QrExec` / `RelExec`，内部按 `StorageDialect` 分派
  （如 `insert_returning` 在 SQLite 用 `last_insert_rowid()`、PG 用 `RETURNING seq`；
  `table_exists` 在 SQLite 查 `sqlite_master`、PG 查 `information_schema`）。
- `crates/platform/src/storage/migrate.rs`：SQLite 迁移链（`SqliteStorage::run_all` 调用）。

### 1.3 已知边界：G00-04-PG 仍 open（不是已完成）

- 台账 `integration-requests/G00/G00-04.yaml`：`status: UNBLOCKED_READY`。S2 端口化
  （双后端 repo + identity `*_with`/`SqliteExec`）已于 2026-12-03 落地，但 **PG 真实验收仍未完成**：
  S3 数据导入与影子读对账、S4 可回退快照与停写窗口、S5 restore drill、S6 真实 PG 版本裁决
  均未完成；`G00-04-PG` 仍 open，**禁止标记 DONE**。
- 平台 repo 层已普遍接收 `&StorageConnection`（如 `crates/platform/src/domain/repo/account.rs`、
  `qr_login.rs`、`governance.rs`、`sessions.rs`），并经 `StorageSqlExec` 调 identity 域的
  `_with` 端口变体（例：`crates/platform/src/domain/repo/account_jobs.rs` 调
  `preferences::list_with(&StorageSqlExec(conn), ..)`；`crates/platform/src/domain/repo/sessions.rs`
  调 `ensure_user_active_with` / `refresh::rotate_outcome_with`）。
- **identity 公开面已完成第二阶段收口（2026-12-03）：单行裸入口 59→0，五链全部落到 `*_with` 端口。**
  - 验收命令 `grep -rn "pub fn .*&Connection" crates/features/identity/src | wc -l`：
    改前（只读复核 `git grep -n "pub fn .*&Connection" HEAD -- crates/features/identity/src | wc -l`）
    = **59**，当前工作树 = **0**。`governance/mod.rs::migrate` 已降为 `pub(crate)` 内部 DDL，不计公开面。
  - 五条链的端口落点（`*_with<E: SqlExec>`，执行器可注入、事务由调用方持有）：
    - preferences：`preferences.rs:545 claim_with`、`:633 cancel_with`、`:666 list_with`；
    - refresh 旋转：`refresh.rs:260 rotate_outcome_with`；
    - governance 活跃用户：`governance/user.rs:157 ensure_user_active_with`；
    - qr_login 刷新：`qr_login.rs:522 refresh_with`；
    - session 序列号旋转：`session/mod.rs:263 rotate_serial_with`。
  - **15 个 A 类纯转发包装已删除**（函数体仅 `name_with(&SqliteExec(conn), ..)`），调用点统一迁移到
    `*_with(&SqliteExec(...), ..)`：identity 内 185 处 + 外部 5 处 `device::register`→`register_with`
    （`server/tests/governance_live_revoke.rs`、`crates/platform/tests/privacy_admin.rs`、
    `crates/platform/tests/governance_device_link.rs`、`crates/platform/tests/governance_admin.rs`、
    `crates/net/tests/governance_link.rs`），合计 190 处；外部 5 个文件已逐一复核。
  - **12 个 B 类「SQLite 事务适配层」保留原名**（`conn: &Connection` 跨行签名；内部
    `unchecked_transaction → *_with/*_tx → commit`，或提交后 `port.dispatch` /
    `GovernCommit.finish(port)`，承担事务边界与事件派发），已逐个补 doc 标注对应端口核心：
    `device::revoke`（`device.rs:382`）、`governance/device::revoke_device`（`governance/device.rs:24`）、
    `governance/user::{suspend:371, unsuspend:451, set_disabled:513, settle_expired:588}`、
    `login_challenge::resend`（`login_challenge.rs:517`）、`preferences::patch`（`preferences.rs:166`）、
    `session::{open:208, open_with:358, open_temp:479, open_default:529}`（`session/mod.rs`）。
    其中 `session::open_with` 名字最易误导：其 doc（`session/mod.rs:350-356`）明确它是 SQLite 事务适配、
    真正端口面是 `open_tx_with`，并非可注入 `SqlExec` 的端口核心。这 12 个是**存量允许**（ratchet 冻结，
    非 `quality-allowlist.json` 豁免），待调用方全部走端口后清零。
    > 口径演进：第一阶段收口时曾记录 27 个跨行入口；第二阶段删除 15 个纯转发包装后收敛为上述 12 个
    > 事务适配层（当前可复现命令：`grep -rnE '^\s*conn: &(mut )?(rusqlite::)?Connection,?\s*$'
    > crates/features/identity/src | wc -l` → 12）。
- **PG 仍未验收（不得写成已完成）**：G00-04 台账保持 `status: UNBLOCKED_READY`，S5 restore drill、
  S6 真实 PG 版本裁决未完成；`crates/features/identity/tests/port_parity.rs` 用 `SqliteExec` 与测试内
  内存 `ScriptedExec` 假实现比对五链成功/错误路径，**ScriptedExec 不是 PG 驱动**。当前
  `crates/platform/src` 静态可见 **20 个** `#[ignore]` PG 集成测试（均带 `requires WXLIKE_TEST_PG_URL`
  理由，分布在 `db.rs` 与 `domain/repo/{account,account_jobs,communities,content_index,governance,
  inbox,qr_login,qr_state,report,sessions,users}.rs`）；收口过程测试运行口径曾记 21 个 ignored、其中
  20 个为 PG（`cargo test -p wxlike-platform --lib` 当前为 80 passed / 20 ignored）。repo 层走端口不等于
  底层状态机/DDL 已在 PG 验收，**在 G00-04-PG 验收前不得宣称 PG 割接完成**。

---

## 2. 边界二：UI v2（`apps/desktop-web` + `core_dispatch`）

### 2.1 进度事实（未完成，不得批量关闭）

- 单一权威源 `scripts/progress_snapshot.py`（读 `docs/full-platform-delivery/group-assessment.json`、
  `tasks.json`、`scripts/wiring-baseline.json`、`ci/jobs/policy/known-gaps.json`）。
  当前 **101 张卡：35 LANDED / 53 PARTIAL / 1 SEAM / 12 RETIRED**（`verified_at` 以重跑输出为准）。
- **53 张 PARTIAL 是"部分接线/待证据"，不是已完成**：不得写成 LANDED，也不得批量关闭。
- 唯一 SEAM：`G01-03`（Rust WASM 网页可运行闭环）。
- 12 张 RETIRED：`G12-01..06` 与 `G13-01..06`（旧移动壳/旧移动功能面，随旧 UI 退役）。

### 2.2 现行桌面/网页入口

- 桌面/网页产品 UI：`apps/desktop-web/`（React 19.2 + Vite 7），是**桌面产品**唯一发布路径。
  另有 `apps/admin/` 管理台 SPA（React 18.3 + Vite 8，由嵌入式 admin（`crates/admin`）托管
  `apps/admin/dist`，见 [`adminx.md`](adminx.md) 与 [`plan/admin.md`](plan/admin.md)），属运营管理面，
  **不是桌面产品发布轨**；二者不要混为一个"唯一前端"。
  - `apps/desktop-web/src/shell/core-contract.ts::CoreHandle`：`dispatch(request)` /
    `subscribe(cursor, handler)`，信封契约 v1（`ActionRequest`/`ActionResponse`/`EventEnvelope`）。
  - `apps/desktop-web/src/shell/platform/port.ts::PlatformPort`：窗口/托盘/自启/快捷键/通知等平台能力。
  - 数据源选择（`apps/desktop-web/README.md`）：`tauri`（真实 Rust 核心，
    `src/shell/platform/tauri-platform.ts`）、`unavailable`（无 Tauri 桥时显示"核心不可用"页，
    不连后端、不伪造数据）、`fixture`（仅 DEV/测试的内存核心，常驻"非验收证据"横幅）。
- Rust 宿主：`ui/src-tauri/` 仅作 Tauri 宿主（`ui/README.md`）。
  - `ui/src-tauri/src/commands.rs::core_dispatch`（`#[tauri::command]`）→
    `ui/src-tauri/src/core_bridge/dispatch.inc::dispatch`；
  - `core_subscribe` → `ui/src-tauri/src/core_bridge/support_subscribe.inc::subscribe`（按游标补发）；
  - `core_capabilities` → `ui/src-tauri/src/core_bridge/dispatch.inc::capabilities`；
  - `ui/src-tauri/src/lib.rs` 的 `generate_handler!` 只保留 `core_dispatch` / `core_subscribe` /
    `core_capabilities` 三个命令。

### 2.3 旧 UI 已退役（C-02），但 UI v2 未完成

- C-02 关闭记录：[`archive/audit-c02-old-ui-retirement.md`](archive/audit-c02-old-ui-retirement.md)
  （2026-11-27 owner 决策）：删除 `ui/src/` 全部旧前端、`ui/scripts/`、旧构建脚本与
  `ui/dist(-web)`；`ui/src-tauri/tauri.conf.json` 的 `frontendDist` 指向 `apps/desktop-web/dist`。
- 守卫：`scripts/check-tauri-host.mjs` 与 `ci.jobs.tests.test_ci.OldUiRetirementTest`
  要求默认宿主指向新 UI 且旧配置不存在。
- **区分两件事**：C-02 关闭 = 旧 UI / raw IPC 入口已移除；`OLD-UI-RETIREMENT` issue 仍 open
  是因为功能等价尚未完成，且 UI v2 自身有 53 张 PARTIAL。**旧 UI 退役不等于新 UI 完工。**

---

## 3. 边界三：管理面 adminx（现行管理面，不是"旧 admin"）

### 3.1 现行形态

- 管理面是 **adminx**：Rust crate `crates/admin`。**#683 起嵌入 `wxlike-server` 进程**
  （`server/src/admin_mount.rs` 装配，`server/src/stack/mod.rs` 托管生命周期），在进程内独立
  回环监听器 `WXLIKE_ADMIN_HTTP`（默认 `127.0.0.1:8090`）上提供 HTTP 面，**仅回环、不并入公网
  `build_app` router、不发布 8090 端口**，并复用 server 的同一个 `PlatformState`。
  `crates/admin/src/bin/wxlike_admin.rs`（`[[bin]] name = "wxlike-admin"`）仍保留为 crate 二进制/
  本地调试入口，但**不再是独立部署的服务进程**；独立容器 `containers/admin/` 与 compose `adminx`
  服务已在 #683 PR2 删除。权威文档 [`adminx.md`](adminx.md)（`test_docs_truth` 锁定其三条边界表述）。
- 配置（`crates/admin/src/config.rs`，全走环境变量）：`WXLIKE_ADMIN_TOKEN`（**必填**读面令牌，
  缺失 server 启动 fail-fast）、`WXLIKE_ADMIN_HTTP`（嵌入式正式监听变量，强制回环）、
  旧 `WXLIKE_ADMIN_BIND`（仅兼容解析，同样强制回环，不得改 `0.0.0.0`）、
  admin 独立 PG `admin` schema（根迁移 `migrations/0002_admin_native.sql`，复用共享 PgPool）、
  `WXLIKE_ADMIN_PLATFORM_TOKEN`、`WXLIKE_PLATFORM_URL`（默认 `http://127.0.0.1:8099`）。
  嵌入式下平台库句柄由组合根对齐到 server 的持久 `WXLIKE_DB`，admin PG schema 在
  `migrations/0002_admin_native.sql`。
- 三条不可动摇边界（[`adminx.md`](adminx.md) 第 1 节）：
  1. **adminx 不写平台库**：`crates/admin/src/read/mod.rs::strict_read_only_path_blocks_writes` /
     `fallback_path_also_blocks_writes`（`SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only=ON`）；
  2. **业务规则不在后台**：工单状态机用 `wxlike-report::Ticket`，审核判定走平台端点；
  3. **没有 MFA 就不能写**：`crates/admin/src/rbac.rs::authorize` 一处生效（RBAC + MFA）。
- HTTP 面：`crates/admin/src/http/mod.rs`、`crates/admin/src/web.rs`；G14 运营闭环在
  `crates/admin/src/g14/`（`commerce` / `identity` / `jobs_privacy` / `publishing` 等）。
- 写操作落点：嵌入式下 admin 经共享 `PlatformState` 复用 server 平台句柄（`App::open_with_platform`）；
  独立 `wxlike-admin` 二进制的旧转发路径仍指向 `wxlike-server` 的 `/api/admin/*`：
  - `crates/platform/src/identity_admin.rs::routes`（`/api/admin/identity/users/{id}/suspend`、
    `devices/{id}/revoke`、`groups/{id}/govern`、`privacy/...` 等）；
  - `crates/platform/src/groups_admin.rs::routes`；
  - server 侧运维面令牌校验见 `server/src/feature_apps.rs`（`/metrics` 等 `x-admin-token`）。

### 3.2 旧 admin 入口核查（本轮只记录，不改代码）

- 当前 workspace 的二进制仅：`wxlike-admin`（`crates/admin`）、`wxlike-cli`（`crates/cli`）、
  `wxlike-mcp`（`crates/mcp`）、`wxlike-server`（`server`）、`uniffi-bindgen` /
  `uniffi-bindgen-dart`（`crates/ffi`）——**没有第二个独立 admin 二进制**。其中 `wxlike-admin`
  二进制在 #683 后仅作嵌入式管理面实现与本地调试入口，**不再有独立容器/服务部署**
  （`containers/admin/` 与 compose `adminx` 已删）；生产由 `wxlike-server` 进程内嵌承载。
- 全仓（排除 `target/`、`node_modules/`）未发现 `*admin*.html` / `*admin*.js` 形式的旧 admin 静态页；
  `server/src/web_static.rs` 托管的是 `apps/desktop-web/dist`。
- **结论：当前树内未发现"未注册的旧 admin 入口"。** adminx 就是现行管理面（#683 起嵌入 server
  回环端口），**不要把它当成待清理的"旧 admin"**；但独立 admin 容器/对外 `0.0.0.0:8090` 部署路径
  已退场，不得在部署配置里复活。若后续在部署脚本、Dockerfile、`server/src` 或静态资源里发现历史
  admin SPA / 旧路由：
  1. 先 `grep -rn "<入口名>"` 全仓（含 `ci/jobs/`、`deploy/`、`docs/`、`integration-requests/`）确认引用；
  2. 核对 CI / 部署 / 测试断言与 `ci/jobs/policy/known-gaps.json` 的 G14 关闭条件；
  3. 在本文档 §3.2 如实登记路径 + 符号与清理建议；**Rust/部署代码由对应 owner agent 处理，本文档任务不改 `.rs`**。

---

## 4. 边界四：SQLite / PostgreSQL 双栈与失败语义

### 4.1 双栈结构

- 方言与 profile：`crates/platform/src/storage.rs::StorageDialect`（`?N` vs `$N`）、
  `StorageProfile`（`StorageProfile::from_env`）。
- 后端枚举：`crates/platform/src/db.rs::DbStorage::{Sqlite(SqliteStorage), Postgres(Arc<PgStorage>)}`；
  `Db::open_profile` 按 profile 路由到 `SqliteStorage::open` 或 `PgStorage::open`。
- 双后端入口：`Db::acquire`（SQLite 交 `StorageConnection::Sqlite`，PG 交 `StorageConnection::Postgres`）、
  `Db::with_tx`（SQLite 走 `ConnectionTx::with_tx` + `StorageConnection::SqliteTx`；PG 走
  `PgStorage::with_tx` 在同一条池连接上 `BEGIN/COMMIT`）、`Db::blocking`（SQLite 阻塞池临界区）。
- PG schema 守卫：`PgStorage::open` 调 `PostgresPool::require_objects` / `require_columns`，
  对照 `crates/platform/src/storage.rs::required_pg_objects`（来自 `crates/platform/tests/schema_snapshot.txt`）
  与 `required_pg_columns`；`crates/platform/tests/pg_schema_parity.rs` 把 SQLite 快照表/视图与 PG
  `CREATE TABLE/VIEW` 的覆盖关系钉成回归（M010–M022，见 [`g00-04-s3-m019-m022-pg-coverage.md`](g00-04-s3-m019-m022-pg-coverage.md)）。

### 4.2 仅 SQLite 支持的路径与受控错误语义

| 场景 | 代码锚点 | PG 下的行为（受控错误，不 panic / 不静默降级） |
| --- | --- | --- |
| 直接取 SQLite 互斥守卫 | `crates/platform/src/db.rs::Db::lock` | 返回 `Err(PlatformError::Storage("postgres 后端没有 SQLite 互斥守卫；调用点须改用 Db::acquire"))` |
| 测试专用的连接 downcast | `crates/platform/src/storage.rs::StorageConnection::sqlite`（`#[cfg(test)]`） | PG 变体返回 `Err(PlatformError::Storage("postgres 连接尚未暴露 SQLite Connection；该 repo 仍在 SQLite 入口"))` |
| 启动时 profile 非法 / PG 缺 DSN | `StorageProfile::parse` / `from_env` | 返回 `PlatformError::Storage`（未知方言、空 PG URL 均拒绝启动） |
| 直接用 SQLite 存储打开 PG profile | `SqliteStorage::open` | 返回受控错误（`Db::open_profile` 已把 PG 路由到 `PgStorage`，此为直接构造护栏） |
| PG schema 缺对象/列 | `PgStorage::open` → `require_objects` / `require_columns` | 打开即失败，提示缺哪张表/列，不带着错 schema 启动 |
| identity/relations 适配层错误归一 | `crates/platform/src/storage/sql_port.rs::{db_err, rel_err}` | `PlatformError::Storage` 映射为 `wxlike_identity::IdError::Storage` / `wxlike_relations::RelError::Storage` |

- identity 公开面单行裸 `pub fn …&Connection` 已清零（59→0，见 §1.3），五链均走 `*_with<E: SqlExec>`
  端口（`preferences::{claim,cancel,list}_with`、`refresh::rotate_outcome_with`、
  `governance::ensure_user_active_with`、`qr_login::refresh_with`、`session::rotate_serial_with`）；
  仅保留 12 个 SQLite 事务适配层（`conn: &Connection`，内部开事务调 `*_with/*_tx` 后提交，见 §1.3）。
  这些适配层与 `StorageSqlExec` 的 PG 适配并存；**任何仍强制裸 SQLite 连接的调用在 PG profile 下都应
  落到上表的受控 `Storage` 错误，而不是 panic、`unwrap` 或偷偷退回 SQLite**。
- 方言差异在适配器内显式分派（`StorageSqlExec::insert_returning` / `table_exists`），
  不允许用"SQLite 语法在 PG 上试错"代替显式分支。

### 4.3 割接纪律（G00-04-PG 未完成）

- `integration-requests/G00/G00-04.yaml` 明确：S2–S6 未完成（PG profile/repo、数据导入与影子读、
  可回退快照与停写窗口、restore drill、真实 PG 版本裁决）；**真实资金仅在验收后的 PG profile 启用**。
- 禁止跨库双写、禁止多 hub 各自事实库；停写切换窗口、影子读对账、回退快照以 G00-04 台账与
  `docs/schema/registry/pg-cutover.md`（若存在）的运行手册为准。
- 当前默认主路径仍是 SQLite（`WXLIKE_DB` 只表示 SQLite 路径，镜像进 `StorageProfile::Sqlite`）；
  PG 是显式 `WXLIKE_STORAGE=postgres` 选择的迁移目标，**不是已完成的默认后端**。

---

## 5. 维护纪律

1. 本文档随边界移动而更新；每条结论必须能 `grep` 到 `路径::符号`，符号改名时同步本文。
2. 历史快照（`docs/archive/audit-*.md`、`docs/full-platform-delivery/` 设计包、`AUDIT_REPORT_R5.md`）
   只记录当时状态，**不得作为当前实现事实引用**；当前事实以本文、`code-quality-audit.md`、
   `scripts/progress_snapshot.py`、`scripts/unwrap-baseline.json` 与代码为准。
3. UI 完成度只认 `progress_snapshot.py` 的 101 卡状态；53 张 PARTIAL 不得在文档或台账里被写成完成。
4. adminx 是现行管理面；storage/PG 的 G00-04-PG 与 UI v2 的 PARTIAL 都是**已知未完成边界**，
   文档如实保留，不为"收敛"而关单或刷新基线。
5. 改动本文后必须复跑 `python3 -m unittest ci.jobs.tests.test_docs_truth`；
   若新增 markdown 本地链接，需确认无断链（归档迁移后已做过一轮全仓引用同步）。
