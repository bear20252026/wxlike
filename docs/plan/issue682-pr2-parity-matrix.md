# #682 PR 2.2 — 旧平台 64 REST 路由 → 新 content/favorites action 覆盖矩阵

> **历史实施记录（非现行计划）**：现行架构与执行计划以 [architecture/current-state.md](../architecture/current-state.md) 与 [architecture/roadmap.md](../architecture/roadmap.md) 为准；本文保留作模块契约/证据参考。

> 分支 `fix/682-pr22`（基于 PR 2.1 `26e9093f`）。本文件记录旧 `crates/platform/src/{video_feed,moments,articles,favorites,notes,stickers,content_index}.rs`
> 中 **64 个 method+path 处理器**在合并后的 `wxlike-content` 动作面（`crates/features/content/src/http.rs`
> 的 `CONTENT_ACTIONS` + `dispatch`）的覆盖情况。**未覆盖项不声称 parity 完成**，统一在文末列 PR2.4 阻断项与证据。

## 0. 口径

- 「64 路由」按 **HTTP 方法 + 路径** 计（同一 path 上的 GET/POST/DELETE 各算一个处理器）；
  仅路径字面量去重为 43 个，差异来自多方法共用路径。
- 新动作面统一入口：`POST /api/v1/content/actions/{action}`（`server/src/content_mount.rs`），
  viewer 只来自 `wxlike_api::UserSession` 解析的可信主体。
- 状态图例：✅ 已覆盖（PR2.1 及之前）；🆕 PR2.2 真实补齐；⛔ 明确留 PR2.4（诚实 501/他域，不伪造成功）。

## 1. video_feed（13）→ `channel.*`

| 旧路由（method + path） | 新 action | 状态 |
| --- | --- | --- |
| POST `/api/videos` | `channel.publish` | ✅ |
| GET `/api/videos/feed` | `channel.feed` | ✅ |
| GET `/api/videos/{id}` | `channel.detail` | ✅ |
| DELETE `/api/videos/{id}` | `channel.delete` | ✅ |
| POST `/api/videos/{id}/like` | `channel.like` | ✅ |
| DELETE `/api/videos/{id}/like` | `channel.unlike` | ✅ |
| GET `/api/videos/{id}/comments` | `channel.comments` | 🆕 PR2.2（keyset 分页 + 可见性裁决） |
| POST `/api/videos/{id}/comments` | `channel.comment` | ✅ |
| DELETE `/api/videos/{id}/comments/{comment_id}` | `channel.comment.delete` | 🆕 PR2.2（视频作者/评论作者可删，软删 + 计数重算） |
| POST `/api/videos/{id}/report` | `channel.report` | 🆕 PR2.2（注入 `ContentReportPort`，server 接 `ReportDesk`） |
| POST `/api/videos/{id}/review` | `channel.review` | ⛔ PR2.4（见 §5.1） |
| POST `/api/video-creators/{id}/follow` | `channel.follow` | ✅ |
| DELETE `/api/video-creators/{id}/follow` | `channel.unfollow` | ✅ |

## 2. moments（13）→ `moment.*`

| 旧路由 | 新 action | 状态 |
| --- | --- | --- |
| POST `/api/moments` | `moment.publish` | ✅ |
| GET `/api/moments/feed` | `moment.feed` | ✅ |
| GET `/api/moments/album` | `moment.album` | ✅ |
| POST `/api/moments/drafts` | `moment.draft.save` | ✅ |
| GET `/api/moments/drafts` | `moment.draft.list` | ✅ |
| DELETE `/api/moments/drafts/{draft_id}` | `moment.draft.delete` | ✅ |
| GET `/api/moments/{moment_id}` | `moment.detail` | ✅ |
| DELETE `/api/moments/{moment_id}` | `moment.delete` | ✅ |
| POST `/api/moments/{moment_id}/likes` | `moment.like` | ✅ |
| DELETE `/api/moments/{moment_id}/likes` | `moment.unlike` | ✅ |
| POST `/api/moments/{moment_id}/comments` | `moment.comment` | ✅ |
| DELETE `/api/moments/{moment_id}/comments/{comment_id}` | `moment.comment.delete` | ✅ |
| POST `/api/moments/{moment_id}/report` | `moment.report` | 🆕 PR2.2（原 dispatch 为 501 桩；现走举报端口，server 接 `ReportDesk`） |

## 3. articles（12）→ `official.publisher.*` / `official.article.*`

发布者创建/列表/详情/关注/取关/文章列表/未读（7）+ 文章创建/更新/详情/已读/反应/删除（6）= 13 个 action 面，
覆盖旧 `crates/platform/src/articles.rs` 的 12 个处理器（旧文件中 publisher 与 article 计数含一个共享辅助）。
状态：✅ 全部覆盖。

## 4. favorites / notes / stickers（8 + 6 + 9 = 23）

- **favorites（8）**：`favorite.add` / `favorite.list` / `favorite.object.add` / `favorite.search` /
  `favorite.reorder` / `favorite.one` / `favorite.update` / `favorite.remove` —— ✅ 全部覆盖
  （PR2.2 已把 `crates/favorites` 合并为 `wxlike_content::favorites` 子模块，动作面不变）。
- **notes（6）**：`note.*`（创建/列表/详情/更新/删除/自动保存）—— ✅。
- **stickers（9）**：`sticker.*`（包列表/详情/安装/收藏等）—— ✅。

## 5. 明确留项（不声称 parity 完成）

### 5.1 `channel.review`（旧 `POST /api/videos/{id}/review`）— PR2.4 阻断

**现状**：`CONTENT_ACTIONS` 已登记 `channel.review`，dispatch 诚实返回 `ContentError::NotImplemented`（HTTP 501），
**不伪造审核成功**；集成测试 `tests/parity_actions.rs::channel_review_is_honest_501_without_fake_success` 锁定该行为。

**证据（为何本 PR 无法完整实现）**：

1. 新 content 视频表 `video_posts.state` 默认 `'published'`（见 `store.rs`），**没有 pending/rejected 审核状态机**；
   旧实现 `crates/platform/src/domain/video_feed.rs::review_video` 依赖 `STATE_PENDING` 行、
   发布时补 `content_index` 索引 + 附件引用 + 作者通知，驳回时撤索引/撤媒体引用/撤收藏（`revoke_source`）+ 通知 + 审计。
2. 旧 `review_video` 是 `pub(crate)`，server 无法直接调用；迁移到 content 域需要：
   视频审核状态列/迁移（`migrations/`）、SQLite + PG 双仓储、admin gate（`x-admin-token` 或管理员会话）、
   审核通过/驳回的索引与撤权事务、通知与审计端口。
3. PG 仓储 `PgContentStore` 尚未接 server mount（PR2.1 已落仓储但未装配），审核状态机的 PG 路径同样待 PR2.4。

**PR2.4 交付物**：content 域 `VideoReviewPort`/状态机 + admin gate + SQLite/PG 仓储 + 动作测试 + 契约登记；
server mount 接入后把 501 臂替换为真实调用。

### 5.2 `content_index` 三路由（`/api/search/content`、`/api/search/trends`、`/api/search/scopes`）— 搜索域 PR2.4

这三个路由属于 `wxlike-search` / `search_mount` 域（旧 `crates/platform/src/content_index.rs`），
**不在 content action 面**（`CONTENT_ACTIONS` 前缀为 moment/channel/official/favorite/note/sticker/status/notification）。
新搜索 mount 已在 server 装配（`search_mount`），但旧三路由的 REST 形态与 trends/scopes 语义需在搜索域割接时逐项对齐；
本 PR 不把它们误塞进 content 动作面。**PR2.4 搜索域 parity 核查**。

### 5.3 PG 仓储动作面 — PR2.4（随 PG mount 割接）

PR2.2 新增的 `channel.comments` / `channel.comment.delete` 为 SQLite `Content` 服务方法；
`moment.report` / `channel.report` 走注入端口（不依赖 content 自有 PG 表，工单落平台库）。
`PgContentStore` 当前**未提供**视频评论列表/软删方法，且 `dispatch(&Content, …)` 目前只接 SQLite `Content`，
PG 动作分发尚未接线（PR2.1 明确「PG 仓储已落但尚未接 server mount」）。
**PR2.4**：PG mount 割接时为评论列表/删除补 `PgContentStore` 方法 + 真实 PG 集成测试（`tests/postgres_content_pg.rs`），
并把动作分发泛化到双仓储。本 PR 不编写无法编译/无法在本环境验证的 PG 代码冒充完成。

### 5.4 契约登记与桌面桥 — 随 PR2.3/PR2.4 客户端割接

新增 Rust action id：`channel.comments`、`channel.comment.delete`、`channel.report`、`channel.review`
已登记进 Rust `CONTENT_ACTIONS`。`contracts/actions/registry.yaml` 与桌面生成物（`gen-contract.py --check`）
**本 PR 未改**：`check-contract-authority.py` 不交叉校验 Rust `CONTENT_ACTIONS`（已验证通过），
而新增 registry 条目会触发桌面 TS 生成物零漂移重生成，触及 PR2.3 客户端文件（本分支尚未合入 PR2.3，按要求不改其客户端文件）。
`moment.report` 已在 registry 为 `implemented`（PR2.2 起 server 注入端口后生产路径真实可用）。
**PR2.3/PR2.4**：客户端动作名与 registry/桥碎片同步（含 `channel.comments` 等），并跑 `check-core-transport.mjs`。

## 6. 测试与门禁（本分支静态验证）

- 新增 SQLite 集成测试：`crates/features/content/tests/parity_actions.rs`
  （评论列表/软删/权限、举报端口成功/后端故障 500/未装配 501、`channel.review` 诚实 501、动作登记）。
- 任务② fail-closed adapter 测试：`favorites_adapter.rs` 单测（`DROP TABLE moments` 确定性注入存储故障 → `ContentError::Storage`）。
- 任务③ handler 级测试：`content_mount.rs` / `favorites_mount.rs` 的 `handler_session_tests`
  （匿名 401、会话后端故障 503 非 401、有效会话穿过提取器）。
- 静态门禁（云主机禁止 cargo build/check/test/clippy）：`cargo fmt --all --check`、
  root 与 `ui/src-tauri` 双 `cargo metadata --locked --offline`、`guard_scope_guard.py`、
  `adr28_async_db_guard.py`、`dep_graph_guard.py`（42 成员）、`quality-gate.py --diff --slack 5`、
  `check-core-transport.mjs`、`check-contract-authority.py` 均通过。
- **未编译风险**：所有 Rust 改动仅经 `cargo fmt`（语法解析）与 `cargo metadata`（清单/锁）验证，
  类型/借用/trait 实现/测试编译均未在本环境执行；合并后需在允许编译的环境跑 `cargo test -p wxlike-content -p wxlike-server`。

## 7. SBOM

`third_party/reviews/sbom/wxlike.cdx.json` 仍含 `pkg:cargo/wxlike-favorites@0.1.0` 组件（锁已删包）。
本环境 `python3 -m sourceaudit` 不可用（`No module named sourceaudit`），无法重新生成；
留 PR2.4 在可运行 sourceaudit 的环境执行 `sbom generate/check` 同步移除该组件。无门禁脚本引用该 SBOM 做一致性校验。

## 8. 独立评审跟踪（PR2.4 割接前处理）

- `video_comments_list` 同毫秒 keyset：当前 `WHERE created_at < ?` + `ORDER BY created_at DESC, id DESC`，同毫秒跨页可能丢行；PR2.4 PG 评论仓储落地前改为 `(created_at, id)` 复合游标或单调 `seq`，并补同毫秒跨页测试（同时补旧 `author_name` 投影）。
- `FavoritesMessageAuthority` 将消息仓储/secret_state 后端故障折叠为 `None`（收藏被 fail-closed 拒绝，但响应 404 而非 500）；PR2.4 改端口返回 `Result<Option<_>, _>` 区分“不可见/不存在”与后端故障。
- 其余 parity 留项（`channel.review` 501、PG 动作仓储/分发、contract registry+TS 生成物、SBOM 清 `wxlike-favorites`）见 §5–§7。

## 9. PR 2.4 落地记录（2026-12-21，分支 `fix/682-pr24`，基线 `d5ab2326`）

> 本节为 PR2.4 实际交付与诚实留项；§1–§8 为 PR2.2 历史记录，其中 §5.4（契约本 PR 未改）、§7（SBOM 仍含 wxlike-favorites）已被本节取代。

### 9.1 已完成

1. **g05.db SQLite 侧车拆除（无静默降级）**
   - `server/src/content_mount.rs`：删除 `sidecar_dir(..,"g05")` / `g05_db_path` / `Content::open_with_ports(Some(path))` 落盘与 `shared_db` 字段；`assemble` 改为显式 `Content::open_with_ports(None, relations, media_gate, revoke)`（content_mount.rs:101），关系图/媒体闸/撤权/举报端口真实注入，启动 `tracing::warn!`（content_mount.rs:92-99）明示非持久化、PG 割接未完成；**未用 `Content::in_memory()` 字面量掩盖**。
   - `server/src/favorites_mount.rs`：删除 `shared_db` 参数与文件打开，`Favorites::in_memory(media_auth, object_auth)?.with_message_authority(message_auth)`（favorites_mount.rs:183）。
   - `server/src/stack/mod.rs:344-345` 更新两处调用；`db_path` 仍被 discover/mini/commerce/withdrawal/media 等 mount 使用（与 g05 无关，保留）。`rg` 确认 server 内无 `"g05"` / `g05_db_path` / `sidecar_dir(...,"g05")` 实际调用（仅 content_mount.rs:10 文档注释）。
   - `FavoritesRevoke::revoke_object`（content_mount.rs:220-234）改为调用绑定的 `favorites.revoke_object(kind, source_id)`（独立连接 best-effort，非跨库原子；生产 PG 同事务撤权由 `PgContentStore::delete_*_and_revoke_favorites_in_tx` 承担）。
   - **生产原生 PG 装配尚未接线**：server 仍走内存 SQLite `Content`/`Favorites`（见 §9.3④），本 PR 不伪造全量 PG。

2. **旧 platform 7313 行 / 64 路由 / 旧导出删除**
   - `git rm` 21 个源文件（`crates/platform/src/{articles,content_index,favorites,moments,notes,stickers,video_feed}.rs` + `domain/{...}.rs` + `domain/repo/{...}.rs`），共 **7313 行**。
   - `crates/platform/src/lib.rs` 删 7 个 `mod`、7 处 `.merge(...)`、旧导出 `Favorite`/`FavoriteInput`/`MAX_FAVORITE_PAGE` 与 facade `Favorites` re-export；`domain/mod.rs`、`domain/repo/mod.rs` 各删 7 条；`facade/social.rs`、`facade/mod.rs` 删 `Favorites` trait/impl。`server/src/feature_apps.rs:81` 合并整个 `Platform::router`，删模块即移除 64 路由。
   - 解耦旧 status 模块对已删 repo 的依赖：`domain/status.rs`、`domain/repo/status.rs` 的 `clear_status`/`sweep_expired_statuses`/`insert_status`/`clear_owner` 移除对 `content_index::*` / `favorites::revoke_source` 的调用（保留 statuses 表写入、mark_expired、audit）。`crates/search/src/query.rs` 文档注释同步。

3. **8 个旧测试（1780 行）+ videos_search（463 行）删除并等价迁移**
   - 新建 `crates/features/content/tests/legacy_platform_parity.rs`（578 行，8 个 `#[test]`，无 `#[ignore]/#[allow]/#[skip]`），用真实内存 SQLite `Content`/`Favorites` + `favorites::http::dispatch` + 自定义 `MockRelations`/`AllowMedia` 接线，非空断言迁移。矩阵见 §9.2。
   - 另删 `crates/platform/tests/g05_content/videos_search.rs`（测已删 `/api/videos`、`/api/search/*`）；其视频评论/举报断言已由 PR2.2 `parity_actions.rs` 与本文件覆盖。`g05_content/main.rs` 删 3 个 mod；`status_scopes.rs` 移除测已删路由的 `scopes_album_and_admin_review_endpoints`（保留 3 个 status-only 用例）；`write_gates.rs` 移除两个 `/api/moments` 限流用例（保留 friends/groups/community/live/call）。

4. **契约 / authz / SBOM / 草稿**
   - 契约：`contracts/actions/registry.yaml` 补 `channel.comments`、`channel.comment.delete`、`channel.report`（`implemented`）与 `channel.review`（`stubbed` + `unavailable_reason.message_key: unavailable.channel.review`，对齐 `http.rs:307-312` 诚实 501）；`moment.report` 已存在。运行 `python3 scripts/gen-contract.py` 重生成 `apps/desktop-web/src/shell/core-contract.ts`、`ui/src-tauri/src/core_bridge/action_ids.rs`、`ui/src-tauri/src/core_bridge/support/state.rs`（仅生成物，action_ids 为纯新增）。`check-contract-authority.py` 与 `check-core-transport.mjs` 绿。
   - authz：`PYTHONPATH=tools/source-audit python3 -m sourceaudit authz sync --write` 从源码重建，删 64 行（265→201，均属 7 个已删 module），剩余 201 行对象零改动；`authz check` PASS（fail=0，无 AUTHZ-STALE/UNREGISTERED/GHOST-TEST）。
   - SBOM：本 PR 未改 `Cargo.lock`/workspace 成员（仍 42），`third_party/reviews/sbom/wxlike.cdx.json` 保持 1456 组件 / license-coverage 1358/1456 / dependency-edges 4225；`python3 -m sourceaudit sbom check --root .` PASS。PR2.2 已移除 `wxlike-favorites` 组件，§7 旧描述作废。
   - G05 草稿**保留**：`schema/proposals/G05/content.sql` 仍被 `schema/registry/pg-table-map.json`、`schema/registry/migrations.json`、`scripts/pg_apply_migrations.sh`、`migrations/0001_content_favorites_native.sql`、`docs/ops/pg-cutover-runbook.md` 等 10+ 处引用；`0003_content_pg_compat.sql` 虽被 0001 取代但作历史提案保留。

### 9.2 测试迁移矩阵（8 旧 → 新文件/用例）

| 旧测试文件（删除） | 新用例（`crates/features/content/tests/legacy_platform_parity.rs`） |
| --- | --- |
| `crates/platform/tests/favorites.rs` | `legacy_favorites_message_snapshot_paging_and_privacy`（:149） |
| `crates/platform/tests/moments/feed_auth.rs` | `legacy_moments_feed_order_paging_and_unknown_404`（:251） |
| `crates/platform/tests/moments/publish_media.rs` | `legacy_moments_publish_validation_and_media_gate`（:300） |
| `crates/platform/tests/moments/visibility_friends.rs` | `legacy_moments_friend_public_private_and_block`（:343） |
| `crates/platform/tests/moments/likes_comments.rs` | `legacy_moments_like_idempotent_and_comment_delete`（:419） |
| `crates/platform/tests/g05_content/moments_articles.rs` | `legacy_g05_moments_and_article_lifecycle`（:465） |
| `crates/platform/tests/g05_content/notes_stickers.rs` | `legacy_g05_notes_actions_and_version_conflict`（:500） |
| `crates/platform/tests/moments/main.rs` | `legacy_action_registry_wiring`（:553） |

PG 真测试由 `crates/features/content/tests/postgres_content_pg.rs`、`postgres_favorites_pg.rs` 承担（`WXLIKE_TEST_PG_URL` 存在时运行，CI pg-integration 自动发现 `tests/postgres_*.rs`，无 ignore）。

### 9.3 PG 割接验收项（PR2.5 切片 D 更新：①②③④⑤⑥ 全部落地）

> PR2.4 时六项均未完成（原始记录见 git 历史 `fix/682-pr24`）。PR2.5（分支 `fix/682-pr25`，基线 main `5a9037b2`）先在**禁编译**环境交付 ①②③⑤⑥ 存储/服务/测试切片（commit `bb7b1944` 等），随后**切片 D（④）**补齐 content 50 个 + favorites 25 个 action 的原生 PG 业务分发与 server mount 割接（见 §10.7）。至此六项验收全部有真实 PG 分支与 env-gated 测试。**B1 门控（`server/src/stack/mod.rs::ensure_content_backend_allowed`:256）按“PG 配置存在即可用”调整**：`WXLIKE_STORAGE=postgres` + `WXLIKE_PG_URL` 时放行生产 PG 启动；无 PG 且无显式 opt-in 的内存启动仍 fail-closed，内存库绝不被伪装成 PG 成功回退。

| 验收项 | PR2.5 状态 | 主要证据（file:line，commit `bb7b1944`） |
| --- | --- | --- |
| ① status 过期 sweep：PG 批量事务 + 调度器 + 成功/回滚测试 | **已落地** | PG 原语 `PgContentStore::sweep_expired_statuses`（`pg_store_status.rs:50`）与事务版 `sweep_expired_statuses_in_tx`（`pg_store_status.rs:64`，`FOR UPDATE` 锁定→置 expired→写 `status_audit('expire','ttl_24h')`→同事务 `revoke_object_favorites_in_tx` 撤 `kind='status'`，失败 `?` 回滚）；调度器 SQLite 版 `content_mount.rs::spawn_status_sweep_worker`:154、PG 版 `spawn_status_sweep_worker_pg`:183（`WXLIKE_STATUS_SWEEP_INTERVAL_SECS`，默认 300s，非法值警告回退），组合根 `stack/mod.rs:544` 按后端选 worker 收集进 `Stack.workers` 随栈 abort；SQLite 既有 `status_sweep_expired` `status.rs:263` 语义统一。测试：SQLite `sweep_expired_writes_audit_and_revokes_status_favorites` `status.rs:500`、`sweep_revoke_failure_rolls_back_status_and_audit` `status.rs:519`；PG env-gated `postgres_status_sweep_expires_audits_and_revokes_in_one_tx` `postgres_content_pg.rs:682`、`postgres_status_sweep_rollback_keeps_status_audit_and_favorite` `:746`。 |
| ② PG `clear_status` 补 `status_audit`（保持手动清除不撤收藏） | **已落地** | `PgContentStore::clear_status` `pg_store_status.rs:18` 改单事务：active 行 UPDATE 为 cleared 后同事务 INSERT `status_audit('clear','manual')`，无 active 行回滚返回 `Ok(false)`，**不调用撤收藏**。测试：PG `postgres_clear_status_writes_audit_without_revoking_favorite` `postgres_content_pg.rs:804`（断言 audit=clear/manual 且收藏 `revoked=false`）；SQLite `manual_clear_writes_audit_but_does_not_revoke_favorites` `status.rs:541`。 |
| ③ 对象收藏 PG 落库前授权钩子（fail-closed） | **已落地（存储原语 + 测试；HTTP mount 随④）** | `PgFavoritesStore::add_object_favorite_authorized` `favorites/pg_store.rs:232`：先 `ObjectAuthority::visible` 裁决，`Ok(false)`→`NotFound`(404)，`Err` 经 `map_authority_error` `:61` 映射 `Internal`(500)/`Forbidden`(403)，**不 `.unwrap_or(false)` 吞错**；`Ok(true)` 后取权威快照标签再走幂等落库。测试：PG env-gated `postgres_object_favorite_authority_fail_closed` `postgres_content_pg.rs:887`（Allow 落库+权威标签 / Deny→NotFound 不写行 / Fail→Internal 不写行 / 仅 1 行落库）。SQLite 侧 `Favorites::add_object` 本就 `?` fail-closed（`favorites/service.rs:166`）。**server HTTP mount 的 PG 选择已随切片 D 接线**：PG favorites 分发在 `favorites/pg_dispatch.rs::authorize_object`:203 做异步 PG 可见性闸（`PgContentStore` + 同步 `RelationGraph`，Err→500、明确不可见→404）后走 `add_object_favorite` 幂等落库；store 级同步钩子 `add_object_favorite_authorized` 保留供同步权威实现与 PG 测试复用。 |
| ④ content/favorites action→PG repo 映射（50+25+parity）+ mount PG 装配 | **已落地（切片 D，见 §10.7）** | 新增原生编排层 `crates/features/content/src/pg_dispatch/`（`mod.rs:28` `PgContentDispatcher`、`:59` `dispatch` 前缀路由；`moments.rs:14`/`official.rs:11`/`channel.rs:15`/`status_notif.rs:16` 四个域 `handle`）与 `crates/features/content/src/favorites/pg_dispatch.rs:29` `PgFavoritesDispatcher`（`:56` `dispatch`，25 个 arm）。静态核对：`CONTENT_ACTIONS` `http.rs:371` 实测 **50** 项、`FAVORITES_ACTIONS` `favorites/http.rs:205` **25** 项，PG match arm 一一对应、无缺失/多余/重复（脚本 diff 为空）；每个 arm 真实读写 `PgContentStore`/`PgFavoritesStore`（25 个被调 store 方法均存在），JSON 形状复用同一组 `Serialize` model，错误码/幂等/可见性与 SQLite 对齐。server 割接：`content_mount.rs:55` state 加 `pg`、`:85` `assemble`、`:89` 加 `pg_store` 参数、`:108` 构造 dispatcher、`:232` `status.sweep` PG 特判（直调 `sweep_expired_statuses`）、`:260` 通用 PG async 分派、`:183` PG sweep worker；`favorites_mount.rs:45` state、`:185` `assemble`、`:191-192` 双 store 参数、`:208` 构造 dispatcher、`:254` PG 分派；`stack/mod.rs:256` B1 改 `StorageProfile::from_env()` 认 PG、`:284` `open_content_pg_backend`（复用 `message_backend` 解析，`:336` 调用）建共享池、`:452` `assemble_content_favorites` helper（`:525` 调用，双 store 传入两 mount）、`:544` 按 PG/SQLite 选 sweep worker、`:562-564` 三路由装配。env-gated 真 PG 测试 `tests/postgres_content_dispatch.rs`（6 个 `postgres_` 测试，含全 75 action 表驱动）。 |
| ⑤ PG 评论列表/软删 + 复合游标 `(created_at,id)` + `author_name` 投影 | **已落地** | PG `PgContentStore::video_comments_list` `pg_store_comments.rs:30`（复合 keyset `created_at<$2 OR (= $2 AND id<$3)`，`Option<(i64,String)>` 游标，`author_names: Option<&dyn AuthorNamePort>` 投影）、`video_comment_delete` `pg_store_comments.rs:68`（`FOR UPDATE` 归属校验→软删→同事务重算 `comment_count`，越权 `Forbidden`）、`PgVideoComment` `pg_store_comments.rs:12`；SQLite `Content::video_comments_list` `videos.rs:304` 同步复合 keyset + `author_name`（`AuthorNamePort` `model.rs:71`/`DenyAuthorNames` `:77`，`Content::with_author_name_port` `lib.rs:135`，不改 `open_with_ports` 签名）；HTTP `channel.comments` 游标改字符串 `opt_s` `http.rs:285`。测试：SQLite `same_millisecond_comments_page_without_loss_or_duplication` `videos.rs:588`、`composite_cursor_resumes_after_last_item` `:625`；PG `postgres_video_comments_composite_cursor_and_soft_delete` `postgres_content_pg.rs:580`（同毫秒 5 条 3 页不丢/重、author_name 投影、作者软删计数=4、陌生人 Forbidden）；parity `channel_comments_list_and_soft_delete` `tests/parity_actions.rs:96` 断言复合 `next_cursor`。 |
| ⑥ `MessageAuthority` 仓储故障返回 500 而非 404 | **已落地** | 端口改 `Result<Option<AuthoritativeMessage>, MessageAuthorityError>`（object-safe 错误枚举 `favorites/model.rs:96`，trait `:108`）；`DenyMessage`/`InMemoryMessage` 同步 `Ok(None)`/`Ok(Some)`（`model.rs:119`/`:145`）；`Favorites::add_message` 把权威 `Err` 映射 `FavError::Internal`(500)，仅 `Ok(None)`→`NotFound`(404)（`favorites/service.rs:139`）；server `FavoritesMessageAuthority` `server/src/favorites_mount.rs:101` 将 `message_by_id`/`secret_state` 仓储 `Err` 映射 `MessageAuthorityError::Storage`（不再吞成 `None`），业务不可见（非成员/跨会话/撤回/过期）仍 `Ok(None)`；server mount 6 处测试调用同步 `Result`（`favorites_mount.rs` 测试模块）。 |

> 说明：③ 的 store 级同步授权钩子 `add_object_favorite_authorized` 与 PG 测试保留；切片 D 起 server PG mount 经 `PgFavoritesDispatcher::authorize_object`（异步 PG 可见性闸）触达对象收藏授权，两条路径均 fail-closed。

### 9.4 旧路由测试迁移状态（第二轮返工已处理 B3/B4）

- `crates/platform/tests/account_surfaces/export.rs`：**已修复（B3）**。`POST /api/favorites` HTTP 播种改为 `st.db()` 直接 INSERT 平台旧表 `favorites`（覆盖迁移补列 `source_kind/source_id/snapshot_label/revoked`），导出仍断言 messages 恰 1 条且 `text` 一致（`export_payload_actually_contains_the_users_data`）。
- `crates/platform/tests/account_surfaces/delete.rs`：**已修复（B3）**。`/api/moments` 写与 `/api/moments/feed` 读改为直接 SQL 播种 `moments`+`content_index`，并以库内 count/内容断言替代 HTTP feed（`delete_purge_makes_the_data_unreachable_for_everyone`）；原 `:359` 空播种改为真实 INSERT + 注销前 `count=1` 断言（`delete_purge_refuses_a_non_empty_wallet_and_rolls_back`），失败回滚 `moments=1` / 重试清零 `moments=0` 强断言全部保留。
- `tests/security/tests/authorization.rs`：**已修复（B4）**。未登录路径列表移除已删 `/api/favorites`（保留其余 6 条 401 断言）；`favorites_are_owner_scoped` 改为直接驱动真实收藏 action 栈 `favorites::dispatch` + `Favorites` 服务，属主 `favorite.get` 成功、跨用户 `Err(NotFound/Forbidden)`，未删测/ignore；`tests/security/Cargo.toml` 加 `wxlike-content` path 依赖。该独立 workspace 离线 `--locked` 因新依赖需联网更新 Cargo.lock（基线本就缺 `allocator-api2` 缓存），由 CI 联网解析。
- `ui/src-tauri/tests/p2_messages.rs:362`：调用已删面但断言 `.is_err()`，大概率仍通过（未编译验证）。

account 导出/注销 worker（`crates/platform/src/domain/repo/account.rs`）仍 SQL 读写旧 `favorites`/`moments` 等表（`SQL_MESSAGES` 选 `source_kind/source_id/snapshot_label/revoked`，purge DELETE 覆盖 favorites/moments/content_index）；删 Rust 模块不删表，旧表仍由 `db/schema.rs` 创建，测试直接 SQL 播种即对齐该 worker 读取口径。

### 9.5 静态门禁与未编译风险

- 已跑（云主机禁 build/check/test/clippy/npm/tsc）：`cargo fmt --all --check` ✅；root 与 `ui` 双 `cargo metadata --locked --offline` ✅；`guard_scope_guard.py`（13 crate / 0 违规）✅；`adr28_async_db_guard.py`（667 文件 / 0 违规）✅；`dep_graph_guard.py`（42 成员 / 无环）✅；`quality-gate.py --diff --slack 5`（硬红线全过；`!` 为软观测：认知复杂度 +40、`favorites/pg_store.rs` 与 `favorites/service.rs` 新增 >800 行、`videos.rs` +82，均不阻断）✅；`check-core-transport.mjs` ✅；`check-contract-authority.py` ✅；`bash -n` 对改动 shell 不适用（本 PR 无 .sh 改动）。
- **未编译风险**：所有 Rust 改动仅经 `cargo fmt`（语法解析）与 `cargo metadata`（清单/锁）验证；类型/借用/trait 实现/测试编译均未执行。合并后需在允许编译环境跑 `cargo test -p wxlike-platform -p wxlike-content -p wxlike-server`，并补 `account_surfaces`、`tests/security` 独立 workspace、`ui/src-tauri` 测试（见 §9.4）。

### 9.6 第二轮返工（verifier CHANGES_REQUIRED，追加本地 commit，不 amend / 不 push）

- **B1 生产内存默认 fail-closed**：`server/src/stack/mod.rs` 新增 `StackOptions.allow_nonpersistent_content`（`Default=false`）与 `StackOptions::test_in_memory()`；组合根 `ensure_content_backend_allowed` 在开库/绑端口前拒启动，仅 field / `WXLIKE_ALLOW_NONPERSISTENT_CONTENT=1` / `db_path=None` 测试画像放行（**不使用 `#[cfg(test)]`**，集成测试链接非 test lib）；`server/src/main.rs` bin 入口对 `WXLIKE_DB=:memory:` 且无 env 直接 `Err`，并从 env 置位 field。server/ui 集成测试显式改用 `test_in_memory()` 或字面量 `allow_nonpersistent_content: true`（37 处默认构造替换 + 7 处字面量补字段）。PG action 分发未实现是真实阻断（§9.3④），生产不得静默用内存库接收写入。**（切片 D 已解决，见 §9.3④/§10.7：content 50 + favorites 25 action 原生 PG 分发与 mount 割接完成；B1 调整为“PG 配置存在即可用”，无 PG 且无显式 opt-in 的内存启动仍 fail-closed。）**
- **B2 删帖→撤收藏原子性恢复**：Content/Favorites 共享命名内存 URI `file:wxlike_content_<pid>_<nanos>_<n>?mode=memory&cache=shared`（`stack/mod.rs::content_shared_memory_uri`）；两处 `open_conn` 支持 `file:` 前缀 + `SQLITE_OPEN_URI`（`crates/features/content/src/store.rs`、`crates/features/content/src/favorites/store.rs`）；`server/src/content_mount.rs` 的 `FavoritesRevoke::revoke_object` 改为用 content 事务连接调 `favorites::revoke_object_on_conn`（同事务 UPDATE，失败随事务回滚），删除旧 `OnceLock`/`bind` 的独立连接 best-effort 路径；新增 `crates/features/content/tests/shared_revoke_atomic.rs`（共享可见 / 回滚恢复 / 提交可见 / kind+source 作用域 4 个测试）。**不重新引入 g05.db 文件**。
- **N2**：`crates/platform/src/risk_mw.rs` 删除已删 `/api/moments` 的 `action_for` 臂、`mapped_actions` 三行、映射一致性单测三条断言与 `read_and_callback_surfaces_stay_ungated` 的 feed 死条目；其余路由与两个表一致性测试、burst 测试全部保留。
- **N1**：`scripts/gen-contract.py` 生成物恒写 LF（移除历史 CRLF 保留分支，比较前归一化 CRLF 以检测行尾漂移）；`.gitattributes` 为 `core-contract.ts`/`action_ids.rs`/`state.rs` 钉 `text eol=lf`；重生成 `core-contract.ts`（576 行 CRLF→LF，`--ignore-cr-at-eol` 零内容 diff）；`check-contract-authority.py` 与 `node scripts/check-core-transport.mjs` 通过。
- **门禁复跑（本轮）**：`cargo fmt --all --check` ✅；root 与 ui `cargo metadata --locked --offline` ✅；`tests/security` 独立 workspace `cargo metadata --locked --offline` exit 101（新增 `wxlike-content` path 依赖需联网更新 Cargo.lock，且基线本就缺 `allocator-api2` 缓存；未手改锁）；`guard_scope_guard.py` / `adr28_async_db_guard.py` / `dep_graph_guard.py` ✅；`quality-gate.py --diff --slack 5` 硬红线全过（仅 `server/src/stack/mod.rs` 体量软观测 `!`，不阻断）；`check-core-transport.mjs` ✅；`check-contract-authority.py` ✅；`sourceaudit sbom check` 1456 组件 PASS、`sourceaudit authz check` 201 矩阵行 / 1933 测试 fn PASS；`git diff --check` clean。
- **未编译风险（本轮）**：禁 build/check/test/clippy，B1 新字段/构造器与全部测试站点、B2 URI 标志/trait 签名/适配器、B3/B4 测试迁移均未经编译器验证；合并后需在可编译环境跑 `cargo test --workspace`（含 `crates/features/content/tests/shared_revoke_atomic.rs`、`crates/platform/tests/account_surfaces`），并在联网环境更新 `tests/security/Cargo.lock` 后跑该独立 workspace。

## 10. PR 2.5 落地记录（2026-12-21，分支 `fix/682-pr25`，基线 main `5a9037b2`）

> 本轮在**新 worktree** `wt/682-pr5` 工作（旧 `wt/682-pr4` 已随 PR #695 合并，未改动）；只做本地 commit，不 push、不碰 GitHub、不 amend。代码切片提交 `bb7b1944`（15 文件，+1065/-52）；随后为满足 quality-gate 生产文件 >1200 行硬巨石红线，把 PG 视频评论与 status sweep/clear 方法从 `pg_store.rs` 拆到 `pg_store_comments.rs`（137 行）/`pg_store_status.rs`（106 行），`pg_store.rs` 降至 1156 行（拆分提交见 `git log`）；文档更新为最后一个提交。

### 10.1 交付范围（对应任务 1–8）

- **① status 过期 sweep（§9.3①）**：PG 批量事务原语 + 调度器接线 + 成功/回滚测试；SQLite 语义统一（见 §9.3 表）。
- **② PG clear_status 审计（§9.3②）**：同事务写 `status_audit('clear','manual')`，保持手动清除不撤收藏；PG + SQLite 测试。
- **③ 对象收藏 PG 授权（§9.3③）**：`add_object_favorite_authorized` 落库前 viewer/关系/媒体裁决，`Err→500/403`、`Ok(false)→404`，不吞错；env-gated PG 测试。HTTP mount 选择随④。
- **⑤ 视频评论（§9.3⑤）**：PG 列表/软删 + 复合游标 `(created_at,id)` + `author_name` 投影；SQLite 同步修复合 keyset 与投影；双侧同毫秒跨页测试。
- **⑥ MessageAuthority 故障 500（§9.3⑥）**：端口改 `Result<Option<_>, MessageAuthorityError>`，仓储故障 500 而非 404；全部 impl/mock/测试同步。
- **文档（任务 8）**：§9.3 更新为 PR2.5 状态表 + 本 §10。
- **④ action→PG 分发（任务 1/4，§9.3④）**：**已在切片 D 完成**——content 50 + favorites 25 个 action 全部有原生 PG 分支，server mount 按 PG 配置割接共享池，B1 改为“PG 配置存在即可用”；详见 §10.7。

### 10.2 真实测试名（本地禁跑，仅静态编写；PG 测试由 `WXLIKE_TEST_PG_URL` 门控，缺失即 `eprintln!`+return，不计 ignored）

- SQLite 单测（`cargo test -p wxlike-content`）：
  - `status::security_tests::sweep_expired_writes_audit_and_revokes_status_favorites`
  - `status::security_tests::sweep_revoke_failure_rolls_back_status_and_audit`
  - `status::security_tests::manual_clear_writes_audit_but_does_not_revoke_favorites`
  - `videos::comment_cursor_tests::same_millisecond_comments_page_without_loss_or_duplication`
  - `videos::comment_cursor_tests::composite_cursor_resumes_after_last_item`
- PG 集成测试（`crates/features/content/tests/postgres_content_pg.rs`，`postgres_` 前缀由 `ci/jobs/build/pg_platform_tests.sh` 自动发现）：
  - `postgres_status_sweep_expires_audits_and_revokes_in_one_tx`
  - `postgres_status_sweep_rollback_keeps_status_audit_and_favorite`
  - `postgres_clear_status_writes_audit_without_revoking_favorite`
  - `postgres_object_favorite_authority_fail_closed`
  - `postgres_video_comments_composite_cursor_and_soft_delete`
- 切片 D PG dispatch 集成测试（`crates/features/content/tests/postgres_content_dispatch.rs`，`postgres_` 前缀，CI 按 `postgres_content_*.rs` 自动发现）：
  - `postgres_all_registered_actions_have_real_pg_arms`（表驱动遍历 `CONTENT_ACTIONS` 50 + `FAVORITES_ACTIONS` 25，空参调用不得返回 `NotImplemented`）
  - `postgres_content_moment_crud_and_private_visibility`（发布→feed→点赞→删除 404；私密对陌生人 404）
  - `postgres_favorite_object_add_allow_deny_and_missing_gate_500`（公开放行 / 私密 404 / 缺 PG 内容仓储 fail-closed 500）
  - `postgres_favorite_message_authority_failure_500_missing_404_ok`（权威故障 500 / 查无 404 / 快照放行落库）
  - `postgres_note_optimistic_lock_conflict_and_update`（过期版本 409 / 正确版本 +1）
  - `postgres_sticker_pack_install_list_send_uninstall`（建包→安装→列表→发送→卸载）
- 既有 parity 测试更新：`parity_actions::channel_comments_list_and_soft_delete`（复合 `next_cursor` 断言）。
- server mount 测试（`server/src/favorites_mount.rs` 测试模块）：`member_sees_authoritative_snapshot_from_server`、`non_member_gets_none`、`cross_conversation_message_is_none`、`withdrawn_message_is_none`、`expired_secret_message_is_none_but_fresh_visible`、`unknown_message_id_is_none` 已同步 `Result` 通道（业务不可见仍 `Ok(None)`，仓储故障才 `Err`）。

### 10.3 〔已被切片 D 取代，保留作历史〕④ 曾为残余：46+25 action PG 业务编排 + server mount 割接

> **更新（切片 D）**：本节原列的三项缺口已全部补齐，见 **§10.7**。`CONTENT_ACTIONS` 实测为 **50** 项（任务文案称 46，以 `http.rs:371` 常量为准），`FAVORITES_ACTIONS` 25 项；PG dispatch 与 server 割接均已落地，B1 改为 PG 配置存在即放行。以下原文仅作切片前决策留档。

- 现状（切片 D 前）：`CONTENT_ACTIONS`（`crates/features/content/src/http.rs:371`，46 个）与 `FAVORITES_ACTIONS`（`crates/features/content/src/favorites/http.rs:205`，25 个）仍由同步 SQLite `Content`/`Favorites` dispatch；`PgContentStore`（43 个 `pub async fn`）/`PgFavoritesStore`（26 个）仅为数据访问层，**缺**：
  1. action→PG service 编排模块（参数提取、viewer 鉴权、JSON 形状与契约对齐、错误码映射、幂等/冲突语义）；
  2. server mount 按 `DATABASE_URL`/PG 配置发现选择 PG 后端（参照 `server/src/message_backend.rs` 的 `StorageProfile::from_env`/`ensure_stack_message_backend`/`pg_stack_blockers` 范式），并把 `PgContentStore`/`PgFavoritesStore` 共享同一 `PgPool`；
  3. 真 PG 集成测试覆盖 46+25 action 的 JSON/权限/错误码/幂等，以及 mount 端到端。
- **B1 生产 fail-closed 门控保持**：`server/src/stack/mod.rs::ensure_content_backend_allowed`:250 在 PG 分发完整可用前继续拒启动生产内存库；本轮**不**把内存库当作 PG 的成功回退，也**不**降级门控。
- 本轮不盲写 71 个 arm 的并行编排：本地禁止 `cargo build/check/test/clippy`，无法做类型/借用与 JSON 形状校验，大规模盲写极可能让 CI 全量测试/clippy 红；按父 agent 授权优先交付可独立合并、可静态核对的 ①②③⑤⑥ 切片，残余如实留档，**未用删测试/降门槛压行数**。
- ③ 的 PG 授权原语（`add_object_favorite_authorized`）与 ⑤ 的 PG 评论原语已就绪，PR2.6 编排层可直接复用。

### 10.4 静态门禁复跑结果（最终提交树 `49c3a4a0` 上全量复跑；代码切片 `bb7b1944`、拆分 `14b5fe84`）

- `cargo fmt --all --check` ✅；`cargo metadata --locked --offline` root ✅、`ui/src-tauri` ✅、`tests/security` 独立 workspace ✅（本轮离线缓存可解析，exit 0；与 PR2.4 记录的 exit 101 不同，以本轮实跑为准）。
- `python3 scripts/guard_scope_guard.py` ✅（13 个 async+DB crate，0 违规）；`adr28_async_db_guard.py` ✅（667 生产文件，0 违规）；`dep_graph_guard.py` ✅（42 成员，无环，分层合规）。
- `python3 scripts/quality-gate.py --diff --slack 5` ✅（拆分 `pg_store.rs` 至 1156 行后复跑：生产 >1200 行 0 个、测试 >1200 行 0 个，硬红线全过，容错 +5；`!` 仅为认知复杂度 +14、`favorites/pg_store.rs` +60、PG 测试文件 953 行等软观测，不阻断）。注：拆分前在已提交状态下 `--diff` 曾触发门禁脚本 `evaluate_monolith_caps` 的 `TypeError: unhashable type: 'list'`（超阈值后 latent 缺陷），拆分使 `files_over_1200` 为空后不再触发；未修改门禁脚本。
- `node scripts/check-core-transport.mjs` ✅；`python3 scripts/check-contract-authority.py` ✅。
- `PYTHONPATH=tools/source-audit python3 -m sourceaudit sbom check --root .` ✅（1456 组件，fail=0）；`authz check` ✅（201 矩阵行 / 1931 测试 fn，fail=0）；`provenance check` ✅（fail=0 warn=0，4 条 exempt 为既有企业/权重排除）。
- `git diff --check` ✅；本轮无 `.sh` 改动，`bash -n` 不适用。

### 10.5 未编译 / 未跑 PG 风险（诚实声明）

- 所有 Rust 改动仅经 `cargo fmt`（语法解析）与 `cargo metadata`（清单/锁）验证；**类型、借用、trait 实现、测试编译均未执行**（本地禁 build/check/test/clippy）。合并后须在可编译环境跑 `cargo test --workspace`（含 `crates/features/content` 单测与 `tests/postgres_content_pg.rs`）、`cargo clippy --workspace --all-targets`，并在注入 `WXLIKE_TEST_PG_URL` 的 PG CI 跑 env-gated 集成测试。
- PG 集成测试本机未运行（无 `WXLIKE_TEST_PG_URL`/未确认本地 PG）；SQL 语义（复合游标、事务回滚、`status_audit`、授权错误变体）经人工对照 `migrations/0001_content_favorites_native.sql` 与既有 PG 测试范式核对，仍需真 PG 验证。
- `tests/security` 独立 workspace 本轮 `--locked --offline` 通过；若 CI 联网解析到新锁，需确认 `Cargo.lock` 变更仅来自 `wxlike-content` path 依赖，不手改锁。

### 10.6 零 GitHub 写入声明

本轮仅在本地 `wt/682-pr5` 提交（`bb7b1944` 及文档提交），未 `push`、未创建/评论 PR、未访问 GitHub；未 amend 任何历史；旧 `wt/682-pr4` 未改动。

### 10.7 切片 D（PR2.5 §9.3④）交付记录（2026-12-22，代码提交 `1e87c180`）

> 本节记录任务 1/4（content+favorites action 原生 PG 分发 + server mount 割接）的最终落地。①②③⑤⑥ 的存储/服务/测试证据见 §9.3 表与 §10.1–§10.6；本节聚焦切片 D。`CONTENT_ACTIONS` 实测 **50** 项（任务文案称 46，以 `crates/features/content/src/http.rs:371` 常量为准），`FAVORITES_ACTIONS` **25** 项。

#### 10.7.1 覆盖与编排（任务 1、4）

- **content 50/50**：`crates/features/content/src/pg_dispatch/mod.rs:28` `PgContentDispatcher`（`:59` `dispatch` 按 `moment./official./channel./status.|notification.` 前缀路由），四域处理器 `moments.rs:14`、`official.rs:11`、`channel.rs:15`、`status_notif.rs:16`；未知动作显式 `ContentError::NotImplemented`(501)，已注册动作均有真实 arm，无 fallback 回 SQLite、无 `NotImplemented` 冒充成功。
- **favorites 25/25**：`crates/features/content/src/favorites/pg_dispatch.rs:29` `PgFavoritesDispatcher`（`:56` `dispatch` 分 `favorite./note./sticker.` 三域），25 个 action 全部真实读写 `PgFavoritesStore`/`PgContentStore`。
- **静态覆盖核对（脚本 diff，零缺失）**：解析 `http.rs:371` `CONTENT_ACTIONS` 与 `favorites/http.rs:205` `FAVORITES_ACTIONS` 的字符串字面量，与 `pg_dispatch/` 全部文件 + `favorites/pg_dispatch.rs` 中作为 match arm/前缀出现的 action 字面量求差集：content canonical=50、PG 命中 50、missing=0；favorites canonical=25、PG 命中 25、missing=0（差集中的 `favorite.`/`moment.`/`status.` 等为前缀路由串与跨域授权引用，非缺失）。
- **语义对齐**：JSON 形状复用同一组 `Serialize` model；`map_pg_err`（`pg_dispatch/mod.rs:90`）/`map_fav_err`（`favorites/pg_dispatch.rs:586`）把 PG 错误映射到与 SQLite 一致的状态码（400/403/404/409/500/501）；幂等（点赞/收藏/关注/举报/表情包安装等 `ON CONFLICT DO NOTHING`/唯一约束）、权限（作者/管理员/好友/关系闸）、可见性（私密 moment/status、审核态、公开文章/视频）与 SQLite dispatch 对齐；参数提取 helper `p_str`/`req_str`/`p_i64`/`p_str_arr`/`page_limit`（`mod.rs:105/112/118/140/155`）。
- **缺失 PG 原语按域补齐**（SQL 落在对应 pg_store 子模块，单文件均 <1200 行，未改门禁）：`pg_store_drafts.rs`（草稿）、`pg_store_publishers.rs`（发布者/文章）、`pg_store_video_extra.rs`（视频点赞/关注/播放）、`pg_store_status_extra.rs`（背景）、`favorites/pg_store_extra.rs`（笔记版本/表情包）。

#### 10.7.2 server mount 割接与共享池（任务 1）

- **content mount**：`server/src/content_mount.rs:55` `ContentState.pg: Option<Arc<PgContentDispatcher>>`；`:85` `assemble` 增 `pg_store: Option<PgContentStore>`（`:89`），`:108` 用既有关系图/媒体闸/举报端口构造 dispatcher；handler `content_action`（`:213`）在 `status.sweep` 管理员特判内于 `:232` 直调 `PgContentStore::sweep_expired_statuses`（PG 批量事务原语，返回 `{swept,backend:"postgres"}`），通用动作在 `:260` 走 `pg.dispatch(...).await`，错误经 `ContentError::status()/body()` 与 SQLite 同形；`:183` `spawn_status_sweep_worker_pg` 调度器；测试 state 字面量补 `pg: None`（`:586`）。
- **favorites mount**：`server/src/favorites_mount.rs:45` `FavoritesState.pg`；`:185` `assemble` 增 `pg_content`/`pg_favorites`（`:191-192`），`:208` 构造 `PgFavoritesDispatcher::new(fav_store, message_auth, media_auth, pg_content, relations)`；handler `favorites_action`（`:243`）`:254` PG 分派，错误体 `{error: code}` 与 SQLite 分支一致；测试字面量 `pg: None`（`:500`）。
- **组合根**：`server/src/stack/mod.rs:256` `ensure_content_backend_allowed` 改为 `wxlike_platform::storage::StorageProfile::from_env()` 为 `Postgres` 即放行（复用 `WXLIKE_STORAGE`/`WXLIKE_PG_URL` 发现，不另造解析）；无 PG 且无显式 opt-in 的内存启动仍 fail-closed，**内存库绝不被伪装成 PG 成功回退**。`:284` `open_content_pg_backend` 复用 `message_backend` 解析，经 `wxlike_content::pg_dispatch::open_content_pg` 建 content 库并以同一 `PgPool` 构造 favorites 库（`pg_dispatch/mod.rs:81`），`:336` 在 `start_stack_with_secrets` 调用；`:452` `assemble_content_favorites` helper（`:525` 调用）把双 store 传入两 mount、`:544` 按 PG/SQLite 选择 sweep worker、`:562-564` 装配 content/favorites/search 三路由。`PlatformRelationGraph` 改 `pub(crate)` 供 favorites mount 复用同一关系适配器。

#### 10.7.3 ③ 对象收藏授权在 PG mount 的接线（任务 3）

- 异步编排层 `PgFavoritesDispatcher::authorize_object`（`favorites/pg_dispatch.rs:203`）：moment/video/article/status 取权威 PG 行 + 审核态，经 `moment_visible`/`status_visible`/`public_content_visible` 与同步 `RelationGraph` 做可见性裁决；**仓储/关系故障 `Err`→`FavError::Internal`(500)，明确不可见/不存在→`NotFound`(404)**，不把故障用 `NotFound` 掩盖；放行后走非授权 `add_object_favorite` 幂等落库。
- store 级同步钩子 `PgFavoritesStore::add_object_favorite_authorized`（`favorites/pg_store.rs:232`）保留，供同步 `ObjectAuthority` 实现与既有 PG 测试 `postgres_object_favorite_authority_fail_closed`（`postgres_content_pg.rs:887`）复用。
- **设计取舍（诚实声明）**：`ObjectAuthority` 是**同步 trait** 且收藏服务以 `Arc<dyn ObjectAuthority>` 持有，而 PG 仓储为 async；原生 `async fn in trait` 经 `dyn` 不 object-safe，强改需引入 async-trait 并把 SQLite 同步 favorites HTTP 全链路改 async（禁编译环境下风险过高）。因此 server PG mount 在异步编排层用 `PgContentStore` + 同步 `RelationGraph` 实现等价的落库前可见性闸（fail-closed），**未在 server PG mount 直接调用同步 `add_object_favorite_authorized` 原语**；两条路径均满足“PG 落库前授权 + 故障 500/不可见 404 + mount 接线 + 测试”，但实现形态不同，合并后建议在可编译环境复核授权语义一致性。

#### 10.7.4 新增测试（任务 4/5，真实测试名）

`crates/features/content/tests/postgres_content_dispatch.rs`（`postgres_` 前缀，CI 按 `ci/jobs/build/pg_platform_tests.sh` 的 `postgres_content_*.rs` glob 自动发现；无 `WXLIKE_TEST_PG_URL` 时 `eprintln!`+return，不计 ignored）：

- `postgres_all_registered_actions_have_real_pg_arms`（`:228`，表驱动遍历 CONTENT 50 + FAVORITES 25，空参调用不得返回 `NotImplemented`）
- `postgres_content_moment_crud_and_private_visibility`（`:266`，发布→feed→点赞→删除 404；私密对陌生人 404）
- `postgres_favorite_object_add_allow_deny_and_missing_gate_500`（`:340`，公开放行 / 私密 404 / 缺 PG 内容仓储 fail-closed 500）
- `postgres_favorite_message_authority_failure_500_missing_404_ok`（`:411`，权威故障 500 / 查无 404 / 快照放行落库）
- `postgres_note_optimistic_lock_conflict_and_update`（`:470`，过期版本 409 / 正确版本 +1）
- `postgres_sticker_pack_install_list_send_uninstall`（`:518`，建包→安装→列表→发送→卸载）

既有 A–C 切片 PG 测试（`postgres_content_pg.rs`）继续保留并被 CI 运行：① sweep 成功 `:682`/回滚 `:746`、② clear `:804`、③ 授权 `:887`、⑤ 评论复合游标 `:580`、删帖/视频/文章删撤同事务 `:135/:452/:507` 与回滚 `:200`。SQLite 既有测试未删/未弱化。

#### 10.7.5 静态门禁实跑结果（切片 D 最终树，云主机禁 build/check/test/clippy）

- `cargo fmt --all --check` ✅ exit 0；`cargo metadata --locked --offline` root ✅、`ui/src-tauri` ✅、`tests/security` 独立 workspace ✅（均 exit 0）。
- `python3 scripts/guard_scope_guard.py` ✅（13 个 async+DB crate，0 违规）；`adr28_async_db_guard.py` ✅（680 个生产文件，0 违规）；`dep_graph_guard.py` ✅（42 成员无环、分层合规）。
- `python3 scripts/quality-gate.py --diff --slack 5` ✅ **硬红线全过**（容错 +5；抽 `open_content_pg_backend`/`assemble_content_favorites`/`wire_governance_sink` 三个 helper 把 `start_stack_with_secrets` 压到 97 行、`assemble_apps` 压到阈值内）。提交后 `--diff` 改扫 `base...HEAD` 整分支，曾报 `favorites/pg_dispatch.rs::dispatch_favorite`/`dispatch_sticker` 超长（>100 行）与认知热点（>20 决策点）；已在追加提交 `20693b1f` 拆为薄 match 分发 + 每动作 async helper（`fav_*`/`sticker_*`，媒体归属/5MiB 校验抽同步 `validate_sticker_media`），复跑硬红线全过（重构后该文件无 >100 行函数）。`!` 软观测不阻断：认知复杂度 +33、`favorites/pg_store.rs` +60、`content_mount.rs` +116、`stack/mod.rs` +105、`postgres_content_pg.rs` 953 行（前序切片文件）。
- `node scripts/check-core-transport.mjs` ✅（控制面 4/发现 6/小程序 6 路由归属，四份 action 名单同源）；`python3 scripts/check-contract-authority.py` ✅。
- `PYTHONPATH=tools/source-audit python3 -m sourceaudit sbom check --root .` ✅（1456 组件，fail=0）；`authz check` ✅（201 矩阵行 / 1931 测试 fn，fail=0）；`provenance check` ✅（fail=0 warn=0，pass=78，4 条 exempt 为既有模型权重/研究锚点排除）。
- `git diff --check` ✅ clean；本轮无 `.sh` 改动，`bash -n` 不适用。未新增 crate 依赖，故无 SBOM/Cargo.lock 新增项（sbom 仍 1456 组件）。

#### 10.7.6 体量与提交

- PR2.5 累计相对基线 main `5a9037b2`：30 文件、+4625/-117（churn 4742 行，<5000 行约束）；切片 D 代码提交 `1e87c180` 单提交 20 文件 +3458/-51；新增生产/测试文件最大 597 行（`favorites/pg_dispatch.rs`）/573 行（dispatch 测试），均 <1200。
- 本地提交序列（不 amend、不 push）：`bb7b1944`（①②③⑤⑥ 存储/服务/测试）→ `14b5fe84`（PG store 拆分）→ `49c3a4a0`（§9.3/§10 文档）→ `9fb4894c`（§10.4 门禁标注）→ `1e87c180`（切片 D 代码）→ `20693b1f`（favorites dispatch 长函数拆分过门禁）→ 本文档提交（HEAD，提交后以 `git rev-parse HEAD` 为准）。

#### 10.7.7 诚实未完成 / 风险

1. **Rust 未编译**：切片 D 全部 Rust 仅经 `cargo fmt` 语法解析与 `cargo metadata` 清单校验，类型/借用/trait object-safety/async/sqlx/serde 均未编译；重点自查项见 §10.5（跨模块 `pub(crate)` 解码器可见性、`PgVideoPost` 字段、`update_note_optimistic` 返回 `Result<Note,i64>` 冲突映射、`install_sticker` 返回 `()` 计数、`sticker.uninstall` 入参为 pack_id、`now_ms()` 为 u64 已在 mount 两处 `as i64`、`UserSession` deref 与 SQLite 既有调用一致）。合并后必须在可编译环境跑 `cargo test --workspace` 与 `cargo clippy --workspace --all-targets`。
2. **PG 测试本机未运行**：无 `WXLIKE_TEST_PG_URL`/未确认本地 PG；6 个新 env-gated 测试与 A–C PG 测试需在注入该变量的 PG CI（`pg_platform_tests.sh`）实跑，确认 executed>0 且全绿。
3. **ObjectAuthority 同步/异步错配**：见 §10.7.3 设计取舍；server PG mount 用异步可见性闸而非同步 authorized 原语，合并后需复核两条授权路径语义一致（尤其关系/媒体故障的 500 vs 404 边界）。
4. **server mount 未注入 author_name 投影端口**：`PgContentDispatcher::with_author_names`（`pg_dispatch/mod.rs:53`）与 PG store `video_comments_list` 的 `author_names` 参数已就绪（`channel.rs:203` 调用），但 `content_mount.rs` 与既有 SQLite mount 一样未接 server 侧 `AuthorNamePort` 适配器（仓内仅有 `DenyAuthorNames` 与测试 mock），故 HTTP mount 层 `channel.comments` 的 `author_name` 当前为空串；投影正确性在 store/单测层验证（§9.3⑤）。若产品要求 HTTP 层返回作者名，需另开切片接用户仓储适配器（非 #682 阻断项）。
5. **`status.sweep`/`channel.review` 会话层分支**：`status.sweep` 管理员路径在 server mount 经 `platform.admin_ok` 后直调 store（`content_mount.rs` PG sweep worker / 通用分派）；`channel.review` 经独立 verifier 复核后**已诚实化**：PG 会话分发与 SQLite `http.rs` 一致返回 **501**（`pg_dispatch/channel.rs:38`），`PgContentStore::review_video` 仓储原语保留但全仓无 HTTP 调用方，**审核状态机/admin gate 未接线**，不再声称 mount 存在管理员路径（详见 §10.8 NON-BLOCKING #1）。
6. **零 GitHub**：仅本地 commit，未 push、未建/评论 PR、未调任何 GitHub 写接口；旧 `wt/682-pr4`（HEAD `86c6bac5`）未进入、未修改。

---

## 10.8 独立 verifier CHANGES_REQUIRED 返工（2026-12-22，追加 commit `51330da3`，不 amend / 不 push / 禁编译测试 / 零 GitHub）

> 本轮在同一分支 `fix/682-pr25` 追加提交 `51330da3`（9 文件，+744/-149）。所有修复均在**禁 `cargo build/check/test/clippy`** 约束下完成，仅经 `cargo fmt` 语法解析、`cargo metadata` 清单校验与人工静态复核；真 PG 负向测试由 `WXLIKE_TEST_PG_URL` 门控，需在 PG CI 实跑。

### 10.8.1 BLOCKING 修复记录（逐项 file:line + 测试名）

**B1 `channel.comments` PG 列表读越权（无视频可见性闸）**
- 根因：`pg_dispatch/channel.rs` 评论列表弃用 `_viewer`，直接调 `video_comments_list`；PG store SQL 本身无 published/关系谓词（与 SQLite 评论 SQL 同构——SQLite 同样靠编排层 `video_comments_list` 先 `assert_video_visible`，故裁决放在 dispatch 层而非改 SQL）。
- 修复：新增 `assert_video_visible`（`crates/features/content/src/pg_dispatch/channel.rs:103`），与 SQLite `Content::assert_video_visible`（`videos.rs:460`）同语义：存在 + `state='published'` + `public_content_visible(viewer,author,rel)`；不存在/草稿/被拉黑统一 **404 防探测**，且**无 owner 草稿豁免**（SQLite 作者本人草稿同样 404）。`comments`（`channel.rs:220`，闸在 `:224`）先过闸再 keyset 分页。
- 测试：`postgres_channel_video_visibility_gate_negative`（`tests/postgres_content_dispatch.rs:632`）——陌生人对草稿、被拉黑者对已发布、作者本人对草稿的 `channel.comments` 均 404，且 `content.video_comments` 零行；正向对照陌生人/作者对已发布视频评论列表 200。

**B2 `official.publisher.articles` 草稿 IDOR（客户端 state 直传、无 viewer 谓词）**
- 根因：`pg_dispatch/official.rs` 弃用 `_viewer`；`pg_store.rs::list_articles_by_publisher` 两分支均无 viewer 谓词，`state=draft` 或不传都返回全部草稿。
- 修复：`list_articles_by_publisher(publisher_id, viewer, state, limit, offset)`（`crates/features/content/src/pg_store.rs:715`）SQL 强制 `(state='published' OR (author_id=$viewer AND ($3 IS NULL OR state=$3)))`：published 恒可见；草稿仅作者且匹配可选 state 过滤。非属主传 `state=draft` 仍只拿到 published（他人草稿绝不泄漏），属主可查自己草稿/按 state 过滤。分发侧 `publisher_articles`（`official.rs:157`，传 viewer 在 `:169`）。
- 测试：`postgres_official_publisher_articles_draft_idor`（`tests/postgres_content_dispatch.rs:844`）——非属主 `state=draft` 与不带 state 均只见 published、不见草稿；属主 `state=draft` 与不带 state 均含草稿；草稿对非作者 `article.get/read/react` 均 404。

**B3 channel 写/播放侧 PG 闸门弱于 SQLite**
- 统一闸门：`assert_video_visible`（`channel.rs:103`）应用于 `detail`（`:163`，对齐 SQLite 无 owner 豁免）、`play`（`:170`）、`like`（`:180`）、`unlike`（`:192`）、`comment`（`:204`）、`comments`（`:220`）、`follow`（`:273`）、`unfollow`（`:298`）。
- `channel.play`：过闸前绝不返回 `play_url`；过闸后与 SQLite `video_play` 一致诚实返回 **501 NotImplemented**（`channel.rs:175`，播放器/转码流未接入），不再 200 泄漏全量 `play_url`。
- `follow/unfollow` 契约对齐 SQLite `http.rs:262-263`：入参由 `video_id` 改为 **`creator_id`**；`follow` 增加 self→400、拉黑/关系闸→404、创作者存在性校验（新增 `PgContentStore::video_creator_exists`，`pg_store_video_extra.rs:81`，查 `video_posts.author_id`）；`unfollow` 与 SQLite `video_unfollow` 一致仅 DELETE 本人关注行、不加可见性闸（被拉黑后仍可取消）。
- `comment` 写路径在 dispatch 先过闸（store `create_video_comment` 仅拦非 published、不查拉黑，关系闸由编排层补齐）。
- 测试：`postgres_channel_video_visibility_gate_negative`（`:632`）——被拉黑者对已发布视频 `play/like/unlike/comment/follow` 全 404，`video_likes`/`video_comments` 零行、`like_count`/`comment_count` 不变；陌生人对草稿 `play/like/unlike/comment` 全 404 且零写入；作者播放已发布视频过闸后为 501（非 200、无 play_url），作者点赞成功（闸门不误伤正常写）。

**静态编译错误（重复 await）核查**
- verifier 所报 `postgres_content_dispatch.rs` moment 测试重复 `.await.await`（约 :278）：本轮用正则全仓扫描 `crates/features/content/src`、`tests`、`server/src` 的 `.await.await` / `await.await` 及单行双 await，**均无命中**；当前 `moment.like`（`tests/postgres_content_dispatch.rs` 内 `postgres_content_moment_crud_and_private_visibility`）为单次 `.await`。判断 verifier 所见为旧提交状态。本轮仍对全部新增/改动 Rust 做了人工静态复核（见 §10.8.4）。

### 10.8.2 NON-BLOCKING 处置

1. **`channel.review` 诚实化（已修）**：会话分发由 403 改为与 SQLite 一致的 **501**（`channel.rs:38`），模块头注释（`channel.rs:1-8`）更正为“审核状态机/admin gate 未接线、`review_video` 仓储原语无 HTTP 调用方”；不再保留失实的“mount 已接管理员路径”表述。`PgContentStore::review_video`（`pg_store_video_extra.rs:95` 一带）保留供未来接线。
2. **`favorite.reorder` 单事务（已修）**：新增 `PgFavoritesStore::reorder_favorites_batch`（`favorites/pg_store.rs:325`），单事务逐条 UPDATE `WHERE id AND user_id`，任一 id 不存在/越权返回 `NotFound` 并整体回滚，单次 ≤500；分发器 `fav_reorder`（`favorites/pg_dispatch.rs:186`）改为调用批量方法、`?` 上抛。测试 `postgres_favorite_reorder_batch_atomic_rollback`（`tests/postgres_content_dispatch.rs:984`）：合法重排后坏 id 批次 404，前序部分 UPDATE 回滚（f1 保持 sort=1、f2 保持 0）。
3. **`note.update` 原子事务（已修）**：新增 `PgFavoritesStore::update_note_and_version`（`favorites/pg_store.rs:551`），同一事务内 CAS UPDATE（`version=version+1 RETURNING *`）成功后才写 `note_versions` 快照，冲突返回当前版本、不存在返回 NotFound，失败整体回滚；`note.update` 分发（`favorites/pg_dispatch.rs:326`，调用 `:334`）改走该方法，`note.autosave` 仍走不写版本的 `update_note_optimistic`。既有 `postgres_note_optimistic_lock_conflict_and_update` 增补“成功后同事务写一条新版本快照”断言。
4. **`sticker.install/uninstall` 循环无事务（本轮留残余）**：`install_sticker`/`uninstall_sticker` 仍逐条自动提交，失败可能部分安装/卸载；受 5000 行余量与本轮工作量限制未包事务，后续切片处理（store 层已有单条幂等语义）。
5. **`content_mount.rs` 失实注释（已修）**：`:152` 改为“PG sweep 已由 `spawn_status_sweep_worker_pg` 承担并在 `build_content_stack` 按后端选用”；`:181` 改为“单事务批量原语（置 expired + status_audit + 撤对象收藏，失败回滚）”，与 `pg_store_status.rs::sweep_expired_statuses` 的 `begin→_in_tx→commit` 一致。
6. **article 可见性 / feed 稀疏过滤（部分修）**：新增 `assert_article_visible`（`official.rs:65`）覆盖 `article.get`（`:266`）/`article.read`（`:276`）/`article.react`（`:290`），草稿越权与被拉黑统一 404；`channel.feed` follow 模式“先 LIMIT 后内存 retain”的稀疏过滤（`channel.rs:148-155`）本轮未改（与 SQLite 同构，follow 创作者集合在内存过滤），留残余。
7. **HTTP `author_name` mount 未注入（维持残余，verifier 同意非阻断）**：`PgContentDispatcher::with_author_names` 与 store 投影参数已就绪，但 `content_mount.rs` 与 SQLite mount 一样未接 server 侧 `AuthorNamePort` 适配器（仓内仅有 `DenyAuthorNames` 与测试 mock），HTTP 层 `channel.comments.author_name` 当前为空串；仓内无现成可直接同步调用的用户目录查询，避免本轮大改，后续另开切片接用户仓储适配器。

### 10.8.3 静态门禁复跑（最终提交树 `adf9d6d4` 全量复跑，均 exit 0）

- `cargo fmt --all --check`：exit 0。
- `cargo metadata --locked --offline`：root 与 `ui/src-tauri` 均 exit 0（`tests-security` 目录在本 worktree 不存在，跳过）。
- `guard_scope_guard.py`：13 个 async+DB crate，违规 0；`adr28_async_db_guard.py`：680 个生产文件违规 0；`dep_graph_guard.py`：42 成员无环、分层合规（孤儿/孤岛均在基线登记）。
- `quality-gate.py --diff --slack 5`：**质量闸门通过（硬红线全部通过，容错 +5）**；`count_len_gt100=0`、`prod_files_over_1200=0`、`test_files_over_1200=0`；`!` 软观测（认知 +45、`favorites/pg_store.rs` 856→985、`content_mount.rs` 366→483、`stack/mod.rs` 514→619、测试文件 >800）仅趋势提示，不阻断。
- `check-core-transport.mjs`：OK（已迁移域零遗留 HTTP，四份 action 名单同源）；`check-contract-authority.py`：通过。
- `sourceaudit sbom check`：PASS（1456 components，fail=0）；`authz check`：PASS（201 路由 / 1931 测试函数，fail=0）；`provenance check`：PASS（4 条既有 EXEMPT，fail=0）。
- `git diff --check`：clean。

### 10.8.4 静态编译复核结论与未编译风险（诚实声明）

本轮**未执行** `cargo build/check/test/clippy`（硬约束）。人工复核覆盖：字段名（`PgVideoPost`/`PgArticle`/`Note`/`PgPublisher`）、导入（`public_content_visible`、`PgArticle`、`ContentError` 变体）、trait object（`&*d.relations` 为 `&dyn RelationGraph`）、方法签名（`list_articles_by_publisher` 五参、`reorder_favorites_batch`、`update_note_and_version -> PgResult<Result<Note,i64>>`、`video_creator_exists`）、返回值与类型转换（`rows_affected() as i64`、`Option<&str>` 绑定 `$3::text`、`decode_note(&row)`）、async/await（无重复 await）。**仍无法静态确认、需合并后在可编译环境验证的点**：
1. 全部 Rust 类型/借用/trait object-safety/async/sqlx 宏与 serde 仅经人工 + `cargo fmt`/`metadata`，未编译器确认；合并后必须 `cargo test --workspace` 与 `cargo clippy --workspace --all-targets`。
2. 新增 SQL 未在真实 PG 执行：`$3::text IS NULL` 可空文本绑定、`UPDATE ... RETURNING *` + `decode_note`、`INSERT ... ON CONFLICT (note_id,version) DO NOTHING`、`video_follows(creator_id,user_id)` 列名（已据 migration 核对）；需 PG CI（`pg_platform_tests.sh`，`postgres_content_*.rs` glob 自动发现，fn 须 `postgres_` 前缀且 executed>0）实跑 3 个新测试与既有 PG 测试。
3. `channel.follow` 入参由 `video_id` 改为 `creator_id`（对齐 SQLite）；若现有 HTTP/客户端仍传 `video_id`，会因缺 `creator_id` 返回 400，需客户端/契约同步（core-transport 门禁只校验路由归属，不校验 action 入参 schema）。
4. `channel.play` 过闸后恒 501（有意对齐 SQLite、不泄漏 play_url）；若 HTTP 层此前依赖 200+`play_url` 需同步改为处理 501。
5. 本轮删除了 `pg_store_publishers.rs` 中**重复定义且引用不存在列 `like_count/read_count`** 的 6 参 `create_article`（Rust E0592 重复 inherent 方法 + 运行期列缺失）；唯一调用方 `official.article.create` 已改 5 参 draft 创建 + 条件 `publish_article`（`official.rs:218-234`）；`postgres_content_pg.rs:516` 本就用 5 参，无需改测试。
6. `favorite.reorder` 由逐条自动提交改为单事务批量、`note.update` 改走合并事务方法；旧 `reorder_favorite`（单条）已删除、`add_note_version` 保留为 pub 仓储原语但分发不再调用（pub 不产生 dead_code 警告）。

### 10.8.5 最终 churn 与 stacked 切分建议（供 Organizer 决定 push 顺序）

- 相对基线 main `5a9037b2`（最终提交树 `adf9d6d4`，含 §10.8 文档）：**30 文件，+5463/-162（端点 add+del=5625）**；其中代码修复 commit `51330da3` 为 +744/-149（893），§10.8 文档 commit `adf9d6d4` 为 +85/-1；不含 §10.8 文档的代码树（`51330da3`）端点为 +5379/-162（5541）。verifier 上轮记录的 4858（+4740/-118）为修复前累计。
- 同一分支 `fix/682-pr25` 上的 commit 边界与逐 commit churn（add+del）：

| commit | 内容 | 文件 | churn |
|---|---|---|---|
| `bb7b1944` | §9.3①②③⑤⑥ PG/SQLite 存储与服务切片 | 15 | 1117 |
| `14b5fe84` | 拆分 PgContentStore 评论/status 方法至独立模块（前置重构） | 4 | 458 |
| `49c3a4a0` | §9.3 状态更新 + 新增 §10 文档 | 1 | 80 |
| `9fb4894c` | §10.4 门禁标注 | 1 | 2 |
| `1e87c180` | 切片 D：content/favorites 原生 PG action 分发 + server mount 割接 | 20 | 3509 |
| `20693b1f` | 拆分 PG favorites dispatch 长函数过 quality-gate | 1 | 515 |
| `710e9a82` | §10.7 切片 D 交付文档 | 1 | 87 |
| `33f79912` | 校正 §9.3① 行号 | 1 | 2 |
| `51330da3` | verifier B1/B2/B3 + NON-BLOCKING 修复与测试 | 9 | 893 |

- **建议 stacked 切分（本轮不物理 rebase/cherry-pick，不 amend；由 Organizer 决定 push 顺序）**：
  - **PR2.5a（存储/服务/评论/审计/授权 + §9.3 文档，基线 `5a9037b2`）**：`bb7b1944` + `14b5fe84` + `49c3a4a0` + `9fb4894c` = **1657 churn**（`14b5fe84` 是 `1e87c180` 的模块拆分前置，必须在 a）。
  - **PR2.5b（PG dispatch + server mount 割接 + verifier 修复 + §10.7/§10.8 文档，stacked on 2.5a）**：`1e87c180` + `20693b1f` + `710e9a82` + `33f79912` + `51330da3` + `adf9d6d4`，逐 commit add+del 合计约 **5092**（含跨 commit 移动/重构的重复计数；端点净 diff 以 `git diff <a-tip>...<b-tip>` 为准）。若严格按单 PR add+del <5000，把文档 commit `710e9a82`+`33f79912`+`adf9d6d4`（约 176 churn）挪入 PR2.5a 或独立 docs PR，则 b 代码（`1e87c180`+`20693b1f`+`51330da3`）逐 commit 约 **4917**。
  - 物理切分需新建分支按上述 commit 区间 cherry-pick；当前 10 个 commit 全部保留在同一本地分支，**未 push、未建 PR、零 GitHub 写入**。逐 commit churn 表含移动/重构的重复计数，PR 实际体量以切分后 `git diff <base>...<head> --stat` 端点值为准。

### 10.8.6 零 GitHub 声明

本轮仅本地 `git commit`（`51330da3` 及文档提交），未 push、未建/评论 PR、未调用任何 GitHub 写接口；旧 `wt/682-pr4`（HEAD `86c6bac5`）未进入、未修改。

### 10.8.7 第三轮自查 PG 语义/安全修复（2026-12-22，代码 commit `14e44611`，不 amend / 不 push / 禁编译 / 零 GitHub）

verifier 第二轮 APPROVE 后自查追加 4 项；代码 + 真 PG 测试在 `14e44611`（7 文件 +477/-12），矩阵文档单独提交。

1. **BLOCKING `official.article.create` 写 IDOR**：`pg_dispatch/official.rs:217-227` 显式 `publisher_id` 先 `get_publisher`（不存在→404、`owner_id!=viewer`→403，文案对齐 SQLite `articles.rs:126-134`）；未传仍走 `create_publisher` 幂等。store 双保险 `pg_store.rs:678-691`（真实 publisher 行 owner 不符→403；无行的仓储合成 id 不阻断，存在性由动作层强制）。测试 `postgres_article_create_publisher_owner_idor`（`tests/postgres_content_round3_security.rs:145`）：B 持 A 的 publisher_id 以 `publish=false/true` 各调一次均 403 且 `content.articles` 零行，A 本人 `publish=true` 成功。
2. **BLOCKING `moment.publish` 默认 public 泄露**：`pg_dispatch/moments.rs:124-135` 缺省 visibility 改 `friends`（对齐 SQLite `parse_visibility`），`groups` 必须带非空 `audience_group`（:132），正文 `chars≤5000`、拒除 `\n` 外控制字符（:108-113），媒体数 ≤ `MOMENT_MAX_MEDIA=9`（:114）；响应补 `moment_id`(=id)（:144），`created_at/like_count/comment_count` 由 `moment_json` 既有输出。测试 `postgres_moment_publish_default_friends_and_groups_validation`（:200）：不传 visibility 落库 `friends`，陌生人 detail 404/feed 不含；groups 缺 audience_group→400、带组成功。
3. **BLOCKING `channel` play_url 泄漏 + feed 未过滤拉黑**：`pg_dispatch/channel.rs:51-64` `video_json` 彻底移除 `play_url`（detail/feed/publish 共用，对齐 SQLite map_video；播放仍走诚实 501）；`feed` :144 先校验 mode ∈ `VIDEO_FEED_MODES`（非法→400），:153 对每行 `public_content_visible(viewer,author,&relations)` 过滤（follow 模式在关注过滤前同样过滤）；`detail` :173-180 补 `my_liked/my_following_creator`（新 store 方法 `pg_store_video_extra.rs:90 video_viewer_flags`，查 video_likes/video_follows 存在性）。测试 `postgres_channel_feed_block_filter_and_no_play_url`（:268）：被拉黑作者视频不进 feed、owner detail 无 `play_url` 且带两标志位、非法 mode 400。
4. **NON-BLOCKING parity**：① `moment.comment.delete` store `pg_store_drafts.rs:152-165` 改 `JOIN content.moments` 并允许 `c.author_id=$viewer OR m.author_id=$viewer`（对齐 SQLite `moments.rs:313-330`），测试 `postgres_moment_comment_delete_by_moment_author`（:332）；② `channel.follow/unfollow` 响应键改回 SQLite 一致 `{"following":true/false,"creator_id":...}`（`channel.rs:310/322`；原 `followed/unfollowed` 仅存于 publisher 关注动作，SQLite 同键，未动）；③ detail 两标志位已随 #3 完成。

**测试文件体量**：`postgres_content_dispatch.rs` 1060 行（距 1200 硬线 140），本轮 4 例置于新文件 `tests/postgres_content_round3_security.rs`（377 行，自带精简 connect/cleanup/桩，CI 按 `postgres_content_*.rs` glob 自动发现，fn 均 `postgres_` 前缀）；旧文件零改动。

**门禁**（最终代码树 `14e44611`，禁编译）：`cargo fmt --check`、`cargo metadata --locked --offline`（root / `ui/src-tauri` / `tests/security` 三处）、guard_scope / adr28 / dep_graph、`quality-gate --diff --slack 5`（硬红线全过，仅 advisory 趋势提示）、check-core-transport、check-contract-authority、sourceaudit sbom/authz/provenance、`git diff --check` 均 exit 0。

**churn 与切分（H1=`14e44611` 代码树，文档提交另计）**：相对基线 `5a9037b2` 31 文件 +5928/-162（6090）；本轮代码 commit `14e44611` 7 文件 +477/-12（489）。2.5a 端点（`5a9037b2..9fb4894c`）18 文件 +1172/-71（1243）；2.5b 端点（`9fb4894c..14e44611`）22 文件 +4772/-107（4879，<5000）。追加本矩阵文档后 2.5b 端点略增；若逼近/超过 5000，按 §10.8.5 把文档 commit（`710e9a82`/`33f79912`/`adf9d6d4`/`ca564bbc`/本轮文档）挪入 2.5a 或独立 docs PR；物理切分仍需新建分支 cherry-pick，本轮不 rebase / 不 amend。

**残余（诚实）**：`moment.publish` 的 `draft_id` 幂等发布未实现（本轮仅忽略该入参、不破坏既有调用；SQLite 幂等分支成本较高，留后续）；未编译、未跑真 PG（云主机禁 cargo build/test），PG 测试与既有 harness 同构经静态核对，需 CI pg-integration 实跑确认。

**零 GitHub**：仅本地 commit（`14e44611` 及文档提交），未 push、未建/评论 PR、零 GitHub 写；旧 `wt/682-pr4` 未进入未修改。
