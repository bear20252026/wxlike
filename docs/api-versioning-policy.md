# HTTP API 版本前缀策略（`/api/v1` 权威化与兼容别名）

> 适用范围：`server/src/**`、`crates/platform/src/**`、`crates/features/content/**`
> 暴露的全部 HTTP 路由。本文是 Task 3（服务端一致性收口）交付的演进策略，
> 只定规则与迁移/下线计划；**本 PR 不做全局前缀迁移、不删任何存量路由**。

## 1. 现状（静态核对，2026-12）

- 路由按 mount 分模块注册，前缀长期不统一：`/api/v1/recognition/*`、
  `/api/v1/translation`、`/api/v1/content/actions/{action}`、`/api/v1/media/*`、
  `/api/v1/scan|qr|nearby|shake` 等已是 v1；同时存在 `/api/calls*`、`/api/groups*`、
  `/api/conv/*`、`/api/history/*`、`/api/moments*`、`/api/articles*`、`/api/communities*`
  等大量非 v1 路径，前缀 25 种以上。
- 全仓 `.route("...")` 字面量静态扫描（`server/src` + `crates`，含未挂载 crate）：
  **v1 约 61 条、非 v1 `/api` 约 402 条**；仅 `crates/platform/src` 被
  `tools/source-audit authz check` 扫描即有 265 条源码路由。
- 结论：任务书早期「服务端无 `/api/v1` 前缀」的描述已过时；**全局一次性改前缀会让
  未在本 PR 改动范围内的桌面/Android 客户端直接 404**，因此采用「权威路径 + 兼容别名」
  的双挂载演进，而不是一刀切重命名。

## 2. 权威与兼容规则

1. **`/api/v1/*` 是唯一权威前缀**：新域、新端点、新动作一律挂 `/api/v1/...`，
   不再新增裸 `/api/<resource>` 路由（运维面 `/health`、`/metrics`、`/endpoints`
   与静态资源 `/app` 除外，它们不是业务 API）。
2. **存量 `/api/*` 保留为兼容别名**：老客户端（桌面、Android）继续可用，
   **禁止单方面删除或改前缀**。别名与权威路径共享同一个 handler 与 state，
   不允许复制两套业务逻辑。
3. **别名实现（双挂载）**：同一 handler 注册两次，axum 0.8 写法示例：

   ```rust
   Router::new()
       // 权威路径
       .route("/api/v1/groups/{group_id}", put(rename_group))
       // 兼容别名（老客户端）；可在响应头标注 Deprecation/Sunset
       .route("/api/groups/{group_id}", put(rename_group))
   ```

   - 两条路径必须走同一提取器、同一鉴权与同一错误模型（`wxlike_api::ApiError`）。
   - 别名路径在文档与 `authz-matrix.json` 中都要登记（矩阵 `path` 与源码字面量一致）。
   - 若同一 handler 同时服务 v1 与旧路径，优先在 handler 内不区分前缀；
     仅在需要差异化响应头（`Deprecation`）时用中间件按匹配路径注入。
4. **新域发现无 v1 时的最小补法**：若后续新增域（本 PR 未新增任何域）的路由只有裸
   `/api/...`，只给该域补 `/api/v1/...` 别名双挂载，**不动存量路由**；
   补完在 `docs/` 与本文件第 5 节登记旧→权威映射。
5. **错误契约不变**：所有版本共用 `{"error": "...", "code": "<stable_code>"}`
   （`code` 来自 `DomainError::code()`），客户端按 `code` 分流，不按前缀猜语义。

## 3. 下线条件与时间线（版本门控，不拍固定日历）

| 阶段 | 版本窗口 | 动作 | 退出条件 |
|---|---|---|---|
| 保留期 | 0.6.x（当前） | v1 权威确立；新域强制 v1；存量 `/api` 原样保留，不删不改 | 桌面/Android 仍有旧前缀调用 |
| 标注期 | 0.7.0 | 存量旧路径响应加 `Deprecation`/`Sunset` 头与服务端调用计数日志；文档标 deprecated；客户端切 v1（依赖 Task 4/5/6 闭环） | 双端均已支持 v1 且灰度无回退 |
| 收敛期 | 0.8.x–1.0.0 | 旧路径保留至少一个 minor 窗口（建议 ≥6 个月 / 两个 minor）；按调用量灰度限流；CI 增加「旧前缀调用」扫描 | 旧前缀连续 30 天零真实调用、双端发布覆盖率达标、回滚预案就绪 |
| 移除期 | 1.0.0 | 删除旧 `/api/*` 别名与对应矩阵条目；删除前在 PR 描述附调用量证据与回滚命令 | 移除 PR 单独评审，不与功能 PR 混做 |

硬约束：**客户端未全部切到 v1 并完成真机冒烟前，不得删除旧路径**；任何下线 PR 必须
可通过还原路由注册回滚（别名是纯增量挂载，回滚即删别名行）。

## 4. 内容域（公众号 / 文章 / 朋友圈 / 状态 / 视频号 / 社区）路由梳理

内容域当前存在**两个 HTTP 入口面**，均已在服务端挂载，不是「两套并行实现」的重复
业务，而是「动作面（v1 权威）+ 资源 REST 面（存量兼容）」的形态：

- **权威动作面**：`POST /api/v1/content/actions/{action}`
  （`server/src/content_mount.rs:115`，Bearer 会话鉴权，`crates/features/content/src/http.rs`
  的 `dispatch`，共 46 个 action）。
- **存量资源 REST 面**（`crates/platform/src/*.rs` 的 `routes()`，经
  `Platform::router` 合并进服务端）：`articles.rs`、`moments.rs`、`status.rs`、
  `video_feed.rs`、`communities.rs`。
- `crates/platform/src/domain/articles.rs`、`crates/platform/src/domain/communities/*`
  是**域内业务逻辑层**（无 `.route(...)`），不是独立 HTTP 路由；HTTP 入口只在上面的
  handler 层文件。

### 4.1 公众号 / 文章：旧 REST → 权威 v1 action（已逐条核对）

| 旧 REST 路径（存量，保留兼容） | 方法 | 权威 v1 action（`POST /api/v1/content/actions/{action}`） |
|---|---|---|
| `/api/publishers` | POST | `official.publisher.create` |
| `/api/publishers` | GET | `official.publisher.list` |
| `/api/publishers/{id}` | GET | `official.publisher.get` |
| `/api/publishers/{id}/follow` | POST | `official.publisher.follow` |
| `/api/publishers/{id}/follow` | DELETE | `official.publisher.unfollow` |
| `/api/publishers/{id}/articles` | GET | `official.publisher.articles` |
| `/api/articles` | POST | `official.article.create` |
| `/api/articles/{id}` | GET | `official.article.get` |
| `/api/articles/{id}` | PUT | `official.article.update` |
| `/api/articles/{id}` | DELETE | `official.article.delete` |
| `/api/articles/{id}/read` | POST | `official.article.read` |
| `/api/articles/{id}/react` | POST | `official.article.react` |

> 协议形状差异：REST 面是「多方法资源路径」，动作面是「单端点 + `action` 名 + JSON
> params」。二者语义对应但请求/响应形状不同，迁移需客户端适配；迁移期老客户端继续走
> REST，新客户端/桥层走 v1 action。**本 PR 不删除 REST 面**（桌面客户端不在改动范围）。

### 4.2 朋友圈 / 状态 / 视频号：语义对应（静态核对，形状需客户端适配）

| 存量 REST 面 | 路径前缀 | 对应 v1 action 前缀 | 备注 |
|---|---|---|---|
| 朋友圈 `moments.rs` | `/api/moments*` | `moment.*`（13 个 action） | `moment.report` 动作面当前显式 `NotImplemented`（走 G14 工单流），与 REST report 存在差异，迁移前需补齐 |
| 我的状态 `status.rs` | `/api/statuses*` | `status.*`（8 个 action） | `DELETE /api/statuses/background` 在动作面无一一对应 action，迁移前补 |
| 视频号 `video_feed.rs` | `/api/videos*`、`/api/video-creators/*` | `channel.*`（10 个 action） | `/api/videos/{id}/report`、`/review` 为审核/举报面，动作面暂无对应；评论列表形状不同 |

### 4.3 社区 / 频道 / 帖子（`communities.rs`，21 条）

`/api/communities*`、`/api/community/{id}/threads`、`/api/channels/{id}/messages|threads`、
`/api/channel/{id}/roles`、`/api/threads/{id}/...` 属于**社区/频道/帖子域**，与内容动作面
的 `channel.*`（视频号）**不是同一域**，当前**没有**对应 v1 action。按第 2.4 条策略：
存量 REST 保留；后续客户端接入该域时，先补 `/api/v1/communities/...`（或动作面）双挂载
与映射表，再谈下线。

## 5. 本 PR（Task 3）落地范围

- 仅新增本文档；**未新增/修改任何业务路由前缀**（本次无新域，按修正范围不做别名代码）。
- 群改名 `PUT /api/groups/{group_id}` 已在 `crates/platform/src/groups.rs` 实现并挂载，
  本次补登 `security/threat-model/authz-matrix.json`，并在 `server/tests/group_rename_api.rs`
  补 200/403/404/400(+422) 回归。
- 后续若执行全局 v1 别名双挂载，按第 2.3 条模式逐域增量进行，每个域一个 PR，
  并在本表登记「旧路径 → 权威路径」。

## 6. 回滚

- 文档回滚：`git revert` 本文件提交即可，无运行时影响。
- 若未来落地了别名双挂载代码，回滚 = 删除新增的 `.route("/api/v1/...", ...)` 别名行
  （旧路径与 handler 从未被删除/改写），还原路由注册后重启服务即恢复。
