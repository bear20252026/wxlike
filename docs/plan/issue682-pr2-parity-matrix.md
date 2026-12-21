# #682 PR 2.2 — 旧平台 64 REST 路由 → 新 content/favorites action 覆盖矩阵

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

### 9.3 PG 割接验收项：本 PR 未完成（诚实阻断，附证据）

> 禁编译环境无法安全盲改 46+25 动作分发与多文件 trait 端口；按父 agent 授权 fallback，本 PR 优先保证删侧车 / 删旧码 / 守卫绿，以下项**未伪造完成**，留后续 PR（建议 PR2.5）在可编译 + 真 PG 环境落地。

1. **status 过期 sweep 事务原语 + 调度器 + 回滚测试 — 未完成**。`PgContentStore` 无批量 expire/sweep 方法（`pg_store.rs` 仅有 `set_status`:982、`list_statuses`:1017、`get_status`:1031、`clear_status`:1040、`react_status`:1055），无批量 `status_audit` 写入、无同事务撤 `kind='status'` 收藏；server 调度器未接线；无回滚测试。SQLite 侧 `Content::status_sweep_expired` 存在但未与 PG 统一。
2. **PG `clear_status` 补 `status_audit` — 未完成**。`pg_store.rs:1040-1053` 仅 `UPDATE content.statuses SET state='cleared'`，无 `status_audit` INSERT（SQLite 已对齐写 audit，PG 未对齐；手动清除本身不撤收藏的语义需在 PG 保持）。
3. **对象收藏 PG 落库前授权钩子（fail-closed）— 未完成**。`PgFavoritesStore::add_object_favorite`（`favorites/pg_store.rs:140-185`）仅校验 `source_id` 非空后 INSERT，签名无 viewer/关系/媒体闸，无可见性裁决；PG mount 未接。SQLite `Favorites::add_object` 经 `self.objects.visible(user,kind,id)?` 裁决（Err→500）。
4. **content/favorites action→repo 映射（Content 46 / Favorites 25 + 新 parity 动作）— 未完成**。`content_mount.rs:101` 与 `favorites_mount.rs:183` 仍 dispatch 到 SQLite `Content`/`Favorites`；`PgPool`/`PgContentStore`/`PgFavoritesStore` 仅为数据访问层，缺 action→PG service 分发 / JSON 形状编排；本 PR 不盲写 46+25 动作 PG 分发。
5. **PG 评论列表/软删 + 复合游标 `(created_at,id)` + `author_name` 投影 — 未完成**。`PgContentStore` 无 `video_comments_list`/`video_comment_delete`（仅 `comment_moment`:334）；SQLite `videos.rs:302-329` 仍用 `created_at < ?` + `ORDER BY created_at DESC,id DESC`，`next_cursor` 仅取 `created_at`（非复合游标，同毫秒跨页可能丢/重），投影仅 `author_id`、缺 `author_name`。SQLite/PG 需同步修并补同毫秒跨页测试。
6. **`MessageAuthority` 仓储故障返回 500 而非 404 — 未完成**。`favorites/model.rs:94-99` trait 返回 `Option<AuthoritativeMessage>`，无 `Result<_,_>` 故障通道；`DenyMessage`:101、`InMemoryMessage`:113 及测试 mock 均无 Err 分支；仓储故障当前折叠为 `None`（收藏被 fail-closed 拒绝但响应 404）。改端口为 `Result<Option<_>,_>` 需同步全部 impl/mock/测试，禁编译环境盲改风险高。

### 9.4 仍引用已删路由的非指定测试（CI 运行时风险，本 PR 未改）

以下不在任务指定的 8 个旧测试内，且多为独立 workspace / HTTP 播种，禁编译环境无法验证，**未盲目改写**，登记为后续 CI 跟进：

- `crates/platform/tests/account_surfaces/export.rs:17`：`POST /api/favorites`（旧路由已删，经 HTTP 播种）。
- `crates/platform/tests/account_surfaces/delete.rs:238,247,273,359`：`/api/moments`、`/api/moments/feed`。
- `tests/security/tests/authorization.rs:25,294,319,326`：`/api/favorites`（`tests/security` 为独立 workspace，非根 `Cargo.toml` 成员，root `cargo metadata` 不覆盖）。
- `ui/src-tauri/tests/p2_messages.rs:362`：调用已删面但断言 `.is_err()`，大概率仍通过（未编译验证）。

account 导出/注销 worker（`crates/platform/src/domain/repo/account.rs`）仍 SQL 读写旧 `favorites`/`moments` 等表（`SQL_MESSAGES`:231 选 `source_kind/source_id/snapshot_label/revoked`，purge DELETE 在 :357/:422/:426/:427/:435）；删 Rust 模块不删表，旧表仍由 `db/schema.rs` 创建。其与 `schema.rs` favorites 列的既有不一致（未见 source_kind/revoked 列）属基线遗留，未在本 PR 深究。

### 9.5 静态门禁与未编译风险

- 已跑（云主机禁 build/check/test/clippy/npm/tsc）：`cargo fmt --all --check` ✅；root 与 `ui` 双 `cargo metadata --locked --offline` ✅；`guard_scope_guard.py`（13 crate / 0 违规）✅；`adr28_async_db_guard.py`（667 文件 / 0 违规）✅；`dep_graph_guard.py`（42 成员 / 无环）✅；`quality-gate.py --diff --slack 5`（硬红线全过；`!` 为软观测：认知复杂度 +40、`favorites/pg_store.rs` 与 `favorites/service.rs` 新增 >800 行、`videos.rs` +82，均不阻断）✅；`check-core-transport.mjs` ✅；`check-contract-authority.py` ✅；`bash -n` 对改动 shell 不适用（本 PR 无 .sh 改动）。
- **未编译风险**：所有 Rust 改动仅经 `cargo fmt`（语法解析）与 `cargo metadata`（清单/锁）验证；类型/借用/trait 实现/测试编译均未执行。合并后需在允许编译环境跑 `cargo test -p wxlike-platform -p wxlike-content -p wxlike-server`，并补 `account_surfaces`、`tests/security` 独立 workspace、`ui/src-tauri` 测试（见 §9.4）。
