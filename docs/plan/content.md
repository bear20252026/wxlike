# G05 内容域实施计划（朋友圈 / 公众号 / 收藏 / 视频号 / 统一搜索 / 状态）

> **历史实施记录（非现行计划）**：现行架构与执行计划以 [architecture/current-state.md](../architecture/current-state.md) 与 [architecture/roadmap.md](../architecture/roadmap.md) 为准；本文保留作模块契约/证据参考。

> 范围：G05-01 ~ G05-06 六张 PARTIAL 卡的**桌面端落地波次**（G00 纯拆分 + 桥碎片 + UI）。
> 契约：`contracts/domains/content/contract.json`、`favorites/contract.json`、`search/contract.json`。
> 桥契约：`desktop-bridge-contract.md` 第七节「全量交付的文件所有权与注册协议」。
> 本轮独占写权限：`crates/features/content/**`、`crates/favorites/**`、`crates/search/**`、
> `apps/desktop-web/src/features/content/**`、`apps/desktop-web/src/features/search/**`、
> `integration-requests/G05/**`、`docs/plan/content.md`，以及**仅新建**
> `ui/src-tauri/src/core_bridge/domains/content.inc`。
> 未改：`dispatch.inc`、`support_state.inc`、`shell/**`、根 `Cargo.toml`、`server/src/lib.rs`、
> `crates/api/**`、`server/src/*_mount.rs`、`contracts/lock-policy*`、`scripts/**`、其他组 crate。

## 0. 本轮定位与与既有实现的关系

`crates/platform/src/` 下已有 G05 六模块的**在线服务端参考实现**（moments/articles/favorites/
notes/stickers/video_feed/content_index/inbox/status，路由在 `Platform::router` 合并，服务端已挂
`/api/moments*`、`/api/publishers*`、`/api/articles*`、`/api/favorites*`、`/api/notes*`、
`/api/stickers*`、`/api/videos*`、`/api/statuses*`、`/api/search/content|trends|scopes`、
`/api/notifications*`）。

本轮按任务所有权把**拆分目标 crate** 与**桌面桥/UI** 落地，供注册波次切换：

| 层 | 本轮产物 | 状态 |
| --- | --- | --- |
| 服务端领域 crate | `crates/features/content`（`wxlike-content`）、`crates/favorites`（`wxlike-favorites`） | 独立 manifest，`cargo check` 通过；**未入根 workspace、未挂 server** |
| 共享检索 | `crates/search` 新增 `content_provider.rs`、`trends_source.rs` | 已是 workspace 成员，`cargo check -p wxlike-search` 通过 |
| 桌面桥碎片 | `ui/src-tauri/src/core_bridge/domains/content.inc` | 新建，**未被 include**（R1 注册） |
| 桌面 UI | `features/content/actions.ts`、`VideoFeedPage.tsx`、`StatusPanel.tsx`、`NotificationsPanel.tsx`；`features/search/actions.ts`、`UnifiedSearchPage.tsx` | 新建，`tsc --noEmit` 结果见第 7 节；**未挂 shell 路由/ACTIONS**（W1） |
| 注册请求 | `integration-requests/G05/G05-registration-round2.yaml` | 待 R1/W1/G00/服务端属主执行 |

> 说明：新 crate 与 `crates/platform` 现存实现是**同一域的两个形态**（拆分目标 vs 当前在线权威）。
> 注册波次由父代理决定：要么把 `server/src/content_mount.rs`/`favorites_mount.rs` 挂到新 crate
> 动作面（桥碎片已按此通路写），要么保留 platform REST、桥碎片改指旧 REST。**本轮不删除、不改动
> platform 任何文件**，避免双权威之外的破坏性变更。

## 1. 六卡实现映射

### G05-01 朋友圈 / 相册 / 可见性（`wxlike-content::moments`）

- 发布 `moment.publish`：文本 ≤5000、图片 ≤9、`visibility∈{public,friends,groups,private}`，
  groups 必须带 `audience_group`；每张 media 经 `MediaGate.owns_uploaded` 校验本人上传；
  同作者+同 media 集合+同正文活跃帖幂等返回首条。
- 读时可见性 `visibility::moment_visible`：作者永远可见自己；双向拉黑立即失效；
  public 放行、friends 需好友、groups 需好友且 `friend_group` 匹配、private 仅作者。
- 时间线 `moment.feed`：候选按 `created_at` 倒序取批后逐条读时裁决，游标 `since`；
  详情 `moment.detail` 无权/不存在统一 404（防探测），附带 active 评论。
- 点赞 `moment.like/unlike`：`moment_likes` 主键幂等，事务内按表重算 `like_count`（不做前端 +1）。
- 评论 `moment.comment`：层级上限 2（顶层 0 / 直接回复 1 / 更深拒绝），reply 必须属同一条朋友圈；
  `comment_count` 事务内重算；评论作者或帖作者可删。
- 草稿 `moment.draft.save/list/delete`：草稿 media 也过上传闸；发布成功删草稿。
- 相册 `moment.album`：按 owner 取带媒体帖并逐条授权。
- 删帖 `moment.delete`（仅作者）：同事务置 deleted、清 `content_index`、清 `content_media_refs`，
  并经 `FavoriteRevokePort`（挂载层用同一连接实现）撤对象收藏。
- 举报 `moment.report`：**NOT_IMPLEMENTED（动作面）**——举报工单由 G14 `crates/report` 承载，
  需 `TARGET_KINDS` 增加 `moment`（见第 8 节）；桥侧旧臂仍可走既有 `/api/reports`。

### G05-02 公众号 / 文章订阅（`wxlike-content::articles`）

- 发布者 `official.publisher.create`：一人一个（`publishers.owner_id UNIQUE`），重复提交返回同一行；
  列表/详情/关注/取关幂等。
- 文章 `official.article.create/update`：受限富文本 `sanitize::sanitize_article_doc`
  （仅 `p/h/link` 块；span 文本拒绝 `<`/`>` HTML 字面量；link 仅 http/https，拒绝 javascript:/data:），
  服务端渲染 `body_html`（转义 + `rel=noopener`）；更新带 `expected_version` 乐观锁，成功 version+1
  并写 `article_versions`。
- 订阅与未读：`official.publisher.follow/unfollow` 幂等；`official.article.read` 写
  `article_reads` 并推进 `publisher_read_cursors.last_seq`（服务端列、跨端共享）；
  `official.publisher.unread` = 已发布且 seq>cursor 的文章数。
- 反应 `official.article.react`：`wow/share/favorite` 三元组唯一（`article_reactions` 主键），再点取消。
- 删除 `official.article.delete`（作者软删）：同事务清索引/媒体引用/撤收藏。
- 推送：**NOT_IMPLEMENTED**——`PushAdapter` 默认 `NotImplementedPush`，订阅未读只落站内收件箱，
  无真实微信/系统推送通道，不伪造送达。

### G05-03 收藏 / 笔记 / 表情包（`wxlike-favorites`）

- 收藏 `favorite.*`：
  - 消息收藏是**快照**（`source_kind=message`，`(user,conv,msg)` 唯一，源删不撤）；
  - 对象收藏是**引用**（`source_kind=object`，部分唯一索引 `(user,source_kind,source_id) WHERE source_id<>''`），
    落库前经 `ObjectAuthority.visible` 先授权（不可见一律 404，防探测）；源删除经
    `Favorites::revoke_object` 同事务 `revoked=1`、正文/媒体/标签清空但**占位不删行**，列表序不跳号；
  - 列表/详情/备注/删除/排序（事务内校验归属）/搜索（LIKE 通配符 `%/_/\` 转义，仅未撤权行）。
- 笔记 `note.*`：`note_id` 客户端幂等键；`update` 带 `expected_version`，冲突回
  `VersionConflict{current}`（http 体带 `current_version`）；`autosave` 同样 version+1 但**不写**
  `note_versions`；显式保存把更新前版本与新版本都写入历史（fixture 期望 `[2,3]`）。
- 表情包 `sticker.*`：
  - 建包校验 license 白名单 `cc0-1.0/cc-by-4.0/cc-by-sa-4.0/agpl-3.0-only`、媒体本人上传图片、
    单张 ≤5MiB、每包 ≤100 张；
  - 安装幂等（`(user,sticker)` 主键，`INSERT OR IGNORE`，返回包内贴纸数），卸载只删本人安装行；
  - 排序/单张删除；发送前 `sticker.send` 校验已安装（真实消息投递由 G03 `messaging.send` 承担）；
  - 删包软删并清除所有用户安装行（删包后安装列表为空）。

### G05-04 视频号创作者流（`wxlike-content::videos`）

- 发布 `channel.publish`：唯一门禁 `MediaGate.transcode_succeeded(media_id)`（G04 `video_refs.state`）
  + 本人上传；同 `(author,media_id)` 幂等。
- 信息流 `channel.feed`：`follow`（已关注创作者，SQL join）/`hot`（赞+评热度）/`recommend`
  （首版规则排序：未拉黑 + 发布时间倒序，**不伪造 AI 个性化**）；游标 `published_at:id` 键集分页，
  拉黑在 Rust 侧过滤。
- 互动：点赞/取消（主键幂等 + 计数重算）、评论（层级 ≤2、同视频归属）、关注/取关创作者（不能关注自己）。
- 播放 `channel.play`：先做发布态与播放权裁决，通过后返回 **NOT_IMPLEMENTED**——桌面播放器/转码流
  播放由 G04 播放器承担，不返回假 `play_url`；UI 把真实原因显示在卡片上。
- 删除 `channel.delete`（作者软删）：同事务清索引/媒体引用/撤收藏。

### G05-05 统一授权搜索 / 热搜 / 通知（`crates/search` + `wxlike-content::notifications`）

- 统一检索：`crates/search` 既有 `unified::SearchService`（多 Provider 归并、稳定游标、
  **先授权后投影**、时间窗双闸）；本轮新增 `content_provider.rs` 的 `PortProvider`
  （`ContentSource`/`ContentAuthorizer`/`ContentProjector` 三端口适配），人/群/消息/内容/收藏
  均可经同一编排接入；`search.content` 动作面由服务端 `search_mount` 装配（待注册）。
- 热搜：`trends_source.rs` 定义 `TrendsSource` 端口与 `UnavailableTrends`（`available=false`），
  `trends_or_unavailable` 在无源/源不可用/取数报错时统一产出 `Unavailable{reason}`，
  **绝不返回空数组冒充榜单**；纯排名仍用既有 `trends::rank_trends_paged`（7 天窗、单作者上限 3、
  去重作者计分）。UI `UnifiedSearchPage` 对 `available=false` 显示真实原因。
- 通知：`notification.list`（`before_seq` 游标 + `unread_count`）、`notification.read`
  （`up_to_seq` 含或 `ids≤200`）；通知在业务写事务内 `notify_in_tx` 插入，`dedupe_key` 部分唯一索引去重，
  `read_at` 服务端列跨端共享。

### G05-06 我的状态 / 好友状态 / 背景 / 到期（`wxlike-content::status`）

- `status.set`：同一 owner 事务内把旧 active 置 `cleared`（唯一 active），新状态
  `expires_at = 服务端 now + 24h`（客户端时间不能决定到期）；受众 `friends/public/private`；
  状态媒体/背景图过本人图片闸；发 `StatusChanged` 事件。
- `status.list`（scope=friends/mine）/`status.detail`：active 且未过期，读时 `status_visible`
  （作者可见、拉黑失效、受众裁决），附带反应数与 `my_reacted`。
- `status.clear`（仅 owner）：置 cleared 并写 `status_audit`。
- 背景 `status.background.save/get`：本人图片闸，每 owner 保留最新草稿（旧草稿 consumed）。
- 反应 `status.react`：`(status_id,user_id)` 唯一，幂等切换。
- 到期 sweep `status.sweep`（服务端定时任务，待注册调度）：active 且 `expires_at<=now` 置 expired、
  撤对象收藏、发 `StatusChanged`、写 `status_audit` 审计。

## 2. 数据流与动作面

```
UI features/content|search/actions.ts (contentCall/searchCall, 注入式 dispatcher)
  → core_dispatch("<family>.<action>", params)
  → ui/src-tauri/src/core_bridge/domains/content.inc (g05_*_router)
  → POST /api/v1/content/actions/<full_action>      (moment/official/channel/status/notification)
  → POST /api/v1/favorites/actions/<full_action>     (favorite/note/sticker)
  → POST /api/v1/search/actions/<full_action>        (search.query/content/trends)
  → server/src/*_mount.rs（父代理注册，会话鉴权 + 受众闸门）
  → wxlike_content::http::dispatch / wxlike_favorites::http::dispatch / wxlike-search 编排
```

- 桥碎片全部走 `require_session` + `call_platform`，Bearer 不出 Rust；501 或
  `body.error=="not_implemented"` 统一翻译为 `BridgeError::NotImpl`，其余走 `status_error`。
- 幂等键同时放信封头（`call_platform`）与 body.`idempotency_key`（`g05_params`）。
- 读动作也统一 POST 动作面（与 G06 commerce 一致）。

## 3. 待注册 —— R1（桥路由 / IMPLEMENTED_ACTIONS / include）

文件：`ui/src-tauri/src/core_bridge/domains/content.inc`（已新建，当前未被 include）。

1. `core_bridge.rs` 在 `dispatch.inc` 之后加：
   `include!("core_bridge/domains/content.inc");`
2. `dispatch.inc::route_for` 增加/替换前缀臂（函数签名与 `dispatch.inc` 其它 router 一致，
   碎片内已提供 `g05_content_router` / `g05_favorites_router` / `g05_search_router`）：

   | head | 路由函数 | 覆盖动作 |
   | --- | --- | --- |
   | `moment` | `g05_content_router::<R>` | moment.*（含旧兼容 id） |
   | `official` | `g05_content_router::<R>` | official.* |
   | `channel` | `g05_content_router::<R>` | channel.* |
   | `status` | `g05_content_router::<R>` | status.* |
   | `notification` | `g05_content_router::<R>` | notification.* |
   | `favorite` | `g05_favorites_router::<R>` | favorite.* |
   | `note` | `g05_favorites_router::<R>` | note.* |
   | `sticker` | `g05_favorites_router::<R>` | sticker.* |
   | `search` | `g05_search_router::<R>` | search.query/content/trends |

   > 旧 `content_router`（根 `content.inc`）与 `search_router`（根 `search.inc`）当前分别承接
   > moment/favorite/sticker 与 search。切换到 g05 路由后，g05 router 覆盖 G05 契约全部动作
   > （含旧 `moment.*`/`favorite.*`/`sticker.*`/`search.query` 兼容 id）；若 R1 选择保留旧路由，
   > 则至少把 `official/channel/status/notification/note` 五个新前缀接到本碎片，moment/favorite/
   > sticker/search 的新增动作在旧 router 内补臂（旧文件非本组所有权）。
3. `support_state.inc::IMPLEMENTED_ACTIONS` 追加碎片末尾三份清单：
   `G05_CONTENT_ACTIONS`（46 个）、`G05_FAVORITES_ACTIONS`（25 个）、`G05_SEARCH_ACTIONS`（3 个），
   合计 74 个 id，与 `features/content/actions.ts`（71 个：46 内容族 + 25 收藏）和
   `features/search/actions.ts`（3 个）逐字一致（已脚本 diff，无差异、无重复）。
   形状为 `&[&str]` action_id 字符串，与既有 IMPLEMENTED_ACTIONS 元素一致；未登记前前端收到
   NOT_IMPLEMENTED，capabilities 不上报。
4. **静态对账测试 `ui/src-tauri/tests/catalog_drift.rs` 需 R1 同步**：该测试把
   `core_bridge.rs` + 一组硬编码 `include_str!` 碎片拼成源码文本，校验「IMPLEMENTED_ACTIONS ↔
   route_for 前缀表 ↔ 各 `*_router` 臂」一致（`prefix_table_routes_every_router_arm`、
   `no_action_is_listed_in_both_the_entry_and_a_router` 等）。当前它**未**包含
   `domains/content.inc`（只含旧根 `content.inc`/`search.inc`）。R1 注册时需：
   - 在 `bridge_source()` 的 include 列表加入 `include_str!("../src/core_bridge/domains/content.inc")`；
   - 确认 g05 路由采用「前缀校验 + 通用 POST」（无逐 action match 臂）能被该测试的臂解析器接受，
     若测试要求逐臂枚举，则在 g05 router 内补 match 臂或按其共享处理器白名单流程登记；
   - 切换 `moment/favorite/sticker/search` 前缀到 g05 router 后，旧根 `content.inc`/`search.inc`
     对应臂的去留需一并处理，避免同一前缀两个 router 造成漂移。
5. **锁定策略**：`dispatch_inner` 在路由前先过 `lock_policy`（codegen 自 `contracts/lock-policy.json`，
   本组禁改）。新前缀 `official/channel/status/notification/note` 未在锁策略白名单时，应用锁定态
   默认 `Locked → UNAUTH`（安全默认，无需改动）；若产品要求锁定态放行某只读动作，由 lock-policy
   属主（G00）在 `contracts/lock-policy*` 加前缀，本组不越权修改。

## 4. 待注册 —— W1（shell ACTIONS / dispatcher 注入 / 路由）

- `apps/desktop-web/src/shell/core-contract.ts` 的 ACTIONS 目录（W1 独占，本组未改）登记
  `CONTENT_ACTIONS`、`FAVORITES_ACTIONS`、`SEARCH_ACTIONS` 的全部值（见各 `actions.ts` 导出）。
- 组合根（`shell/store.tsx` 或 CoreHandle 就绪处）注入：
  `setContentDispatcher(core)`（`features/content/actions.ts`）、
  `setSearchDispatcher(core)`（`features/search/actions.ts`）。未注入时页面如实显示
  「核心桥尚未注册（待 R1/W1）」，不回退旧 HTTP 出口伪造数据。
- shell 路由挂载新页面（本组未改 `shell/**`）：
  - `features/content/VideoFeedPage.tsx`（视频号）
  - `features/content/StatusPanel.tsx`（我的/好友状态）
  - `features/content/NotificationsPanel.tsx`（通知收件箱）
  - `features/search/UnifiedSearchPage.tsx`（统一搜索 + 热搜诚实态）
  - 既有 `features/content/MomentsPage.tsx`、`ArticlesPage.tsx`、`FavoritesPage.tsx`、
    `StickerPanel.tsx` 已覆盖朋友圈/公众号/收藏/表情包（沿用其既有 `api.ts` REST 通路；
    切换到动作面由 W1/父代理决定，本组未破坏其编译）。

## 5. 待注册 —— G00/R1（workspace member）与服务端挂载（父代理）

- 根 `Cargo.toml` `workspace.members` 增加：
  - `crates/features/content`
  - `crates/favorites`
  （`crates/search` 已是成员。）
  入册后把两 crate `Cargo.toml` 的显式版本/依赖与自带空 `[workspace]` 表转回
  `*.workspace = true` 继承（与 `crates/features/commerce` 一致）；当前为在**不改根 Cargo.toml**
  前提下独立 `cargo check`，使用显式版本 + 空 `[workspace]` 成为独立工作区根。
- 服务端挂载（本组禁止改 `server/src/lib.rs` 与 `server/src/*_mount.rs`）：
  - `server/src/content_mount.rs`：会话鉴权后调 `wxlike_content::http::dispatch`，
    挂 `/api/v1/content/actions/:action`；装配 `RelationGraph`（G02）、`MediaGate`（G04）、
    `Clock`、`EventSink`、`PushAdapter`、`FavoriteRevokePort`（与 favorites 共享连接/事务）。
  - `server/src/favorites_mount.rs`：调 `wxlike_favorites::http::dispatch`，
    挂 `/api/v1/favorites/actions/:action`；装配 `MediaAuthority`（G04）、`ObjectAuthority`
    （内容可见性，复用 wxlike-content visibility）。
  - `server/src/search_mount.rs`：装配 `SearchService`（注册 moment/article/video/status/favorite/
    person/group/message 的 `PortProvider`）与 `TrendsSource`（content_index 7d 去重聚合），
    挂 `/api/v1/search/actions/search.content|search.trends`。
  - 状态到期 sweep 注册服务端定时任务（调用 `Content::status_sweep_expired`）。
- 数据库迁移：两 crate `store.rs` 内建表 DDL（content：moments/moment_likes/moment_comments/
  moment_drafts/content_media_refs/publishers/articles/article_versions/publisher_follows/
  article_reads/publisher_read_cursors/article_reactions/video_posts/video_likes/video_comments/
  video_follows/statuses/status_reactions/status_background_drafts/status_audit/notifications/
  content_index；favorites：favorites/notes/note_versions/sticker_packs/stickers/user_stickers）。
  挂载时由 G00 统一编号进 `schema/proposals/G05/content.sql` 与 `favorites.sql`，并与
  `crates/platform` 既有 `SCHEMA_G05` 对齐字段，避免双份迁移冲突。

## 6. 自检

- `cargo check -p wxlike-search`（`crates/search` 为 workspace 成员）：见第 7 节真实 exit code。
- `cargo check --manifest-path crates/favorites/Cargo.toml`、
  `cargo check --manifest-path crates/features/content/Cargo.toml`（独立 manifest）：见第 7 节。
- `npx tsc --noEmit`（`apps/desktop-web`）：见第 7 节；他人并行改动造成的错误只报告、不代改。
- 未运行 `cargo test`（任务要求只 check）；未改测试期望；未使用 raw IPC（UI 只经 actions.ts
  注入式 `core_dispatch`）。

## 7. 自检结果（真实运行，2026-12-06）

仅检查本组 crate，未用 `--all-targets`、未跑 `cargo test`；cargo 经
`export PATH="$HOME/.cargo/bin:$PATH"`、`CARGO_TARGET_DIR=$PWD/target` 复用缓存。

| 命令 | 结果 | 备注 |
| --- | --- | --- |
| `cargo check -p wxlike-search` | **EXIT=0** | 仅 1 条 workspace 既有警告（未使用依赖 `x25519-dalek`，非本轮引入） |
| `cargo check --manifest-path crates/favorites/Cargo.toml` | **EXIT=0** | 独立 manifest（空 `[workspace]`） |
| `cargo check --manifest-path crates/features/content/Cargo.toml` | **EXIT=0** | 注入端口 `push` 已加 `#[allow(dead_code)]` 说明，无警告 |
| `cd apps/desktop-web && npx tsc --noEmit` | **EXIT=0** | 0 个 `error TS`；本组新增/修改文件无类型错误 |

- 首轮 tsc（`/tmp/g05_tsc.log`）曾因 `features/content/actions.ts` 块注释内 `moment.*/official.*`
  的 `*/` 提前闭合注释报 64 个解析错误；已改写注释措辞，复跑（`/tmp/g05_tsc2.log`）EXIT=0。
- 桥碎片 `domains/content.inc` **未被 include**，故不在本轮 `cargo check` 范围；其函数签名已逐一对齐
  `domains/commerce.inc` 的 `commerce_router`（`AppHandle/AppState/CoreState/CoreRequest → Result<Value,BridgeError>`）
  与 `call_platform` 调用形状，R1 include 后由 ui crate `cargo check` 与 `tests/catalog_drift.rs` 兜底。
- 未运行 `cargo test`（任务明确要求只 check）；未改任何测试期望；未使用 raw IPC。

## 8. 剩余具体缺口（诚实清单）

1. **服务端挂载未注册**：`/api/v1/content|favorites|search/actions/*` 尚不存在；桥碎片在 R1
   include 并切路由前，UI 经 dispatcher 会得到 NOT_IMPLEMENTED（本地未注入）或 404（桥已接但服务端未挂）。
2. **workspace 成员未注册**：两新 crate 当前独立 manifest，根 `cargo check --workspace` 不含它们；
   入册 + manifest 转回继承由 G00/R1 执行。
3. **真实推送通道缺失**：`PushAdapter` 默认 NOT_IMPLEMENTED；订阅未读/点赞通知只落站内收件箱。
4. **桌面播放器缺失**：`channel.play` 授权后返回 NOT_IMPLEMENTED；播放/转码流由 G04 播放器承接。
5. **热搜真实源待装配**：`TrendsSource` 默认 `UnavailableTrends`；需 search_mount 接 content_index
   7d 去重聚合（纯排名函数已在 `trends.rs`）。
6. **举报工单跨组**：`moment.report` 动作面返回 NOT_IMPLEMENTED；需 G14 在 `crates/report`
   `TARGET_KINDS` 增加 `moment/article/video/status`，桥侧旧 `/api/reports` 臂可先行。
7. **删帖撤收藏的跨 crate 同事务**：`FavoriteRevokePort` 已留端口（接收 `&Connection`），
   挂载层需用与 content 同一 SQLite 连接/事务实现 favorites 撤权 SQL；当前默认 noop。
8. **shell 路由与 ACTIONS、dispatcher 注入**：W1 未执行，新页面暂不能从导航进入；
   既有 content 页面仍走旧 `api.ts` REST，未强制切动作面。
9. **状态 sweep 调度**：`status_sweep_expired` 方法已就绪，服务端定时器/cron 待注册。
10. **与 platform 在线实现的切换决策**：新 crate 动作面 vs 既有 `/api/*` REST 的权威归属，
    需父代理在注册波次拍板；本轮未改动 platform，避免双权威破坏。
