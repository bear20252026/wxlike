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
