# 03 · 服务端 API 只读架构审计（server/** + 相关 crates/**）

> 审计基线：`origin/main` = `9fe3a6d`（0.4.3）。审计树：`/home/user/Doubao/chats/38455306599034882/wt/audit-044`。
> 范围：`server/src/**`（31 个 `.rs`，约 8,400 行）+ 被 `build_app` 合并进同一 Router 的 `crates/platform`、`crates/core`、`crates/message`、`crates/net`、`crates/features/*`、`crates/video`、`crates/service-catalog`。
> 方法：只读静态审计（`grep`/`Read`/脚本解析路由注册点）。**未改代码、未 commit/push、未跑服务或测试**；凡未逐行读到的分支均显式标注「未逐行验证」。
> 证据格式 `文件:行`（相对审计树根）。状态标记：**[仍存在]** / **[已修复]** / **[未验证]**。
> 严重度：P0=数据/安全/崩溃；P1=功能不可用或架构级根因；P2=体验与维护性；P3=整洁度。
> 纪律：每条结论尽量带证据；无证据写「未验证+原因」，不臆造。

---

## 0. 结论摘要（先看这里）

1. **鉴权主干是健康的**：平台会话用不透明随机 token（`crates/platform/src/auth.rs:38`、`auth.rs:84-151`），`Authed` 提取器统一解析；消息/会话/群/密聊/钱包/媒体的**资源归属校验在域层基本到位**（`crates/platform/src/domain/media.rs:300-340`、`crates/platform/src/domain/read.rs:132,159,178`、`server/src/history/model.rs:11-15`）。未发现可直接利用的「任意会话读消息」IDOR；但存在 **1 个匿名用户枚举口**（`GET /api/profile/{user_id}`，`crates/platform/src/users.rs:29` 路由 + `users.rs:285-298` handler 无 `Authed`）和若干「只校验登录、不校验归属」的长尾写口（见 §4）。
2. **幂等在消息发送主链路上成立，但响应体不完整、跨表非事务**：发送幂等维度 `(user_id, conv_id, idempotency_key)` 经 SHA256 截断派生 `msg_id`（`server/src/history/model.rs:156-166`），重放同参返回同一 `msg_id`（`server/src/history/handlers.rs:264-282`），并发双写由 `messages.msg_id` 部分唯一索引兜底（`crates/core/src/store.rs:147-149`）。**但 HTTP 发送响应 `send_ok` 只有 `{msg_id,conv_id,accepted}`，不含 seq/sent_at/body**（`server/src/history/handlers.rs:165-171`）；归档库与信箱镜像**不在同一事务**（`crates/net/src/mq_hub/delivery.rs:214-225`），信箱缺失时历史回退到归档全局 `row.seq`（`server/src/history/handlers.rs:59-75`、`handlers.rs:482-483`）——这正是历史上「重放 seq 错/0、客户端 DB 判重兜底」的残留根因。
3. **seq 有两套编号且语义不同**：信箱 `owner_seq` 是会话内单调序号、事务内分配并在重复 `msg_id` 时回滚（`crates/message/src/store/tx.rs`、`crates/message/src/store/mailbox.rs:80-94`）；归档 `messages.seq` 是全局 `AUTOINCREMENT` rowid（`crates/core/src/store.rs:80`）。历史接口优先信箱 seq，空信箱回退归档 rowid（`server/src/history/handlers.rs:44-75`），两套游标混用是 P1 一致性隐患。
4. **桌面矩阵 A 表 82 项计数抽样复核通过**（脚本解析 = 70 真实 / 1 演示 / 11 未实现，与 `docs/win-action-matrix.md:24` 一致）；但**矩阵存在事实性过时**：它称「`server/src` 无 official/publisher 路由」（`docs/win-action-matrix.md` §一.6 第 80 行），实际服务端有 REST `/api/publishers`、`/api/articles`（`crates/platform/src/articles.rs:20-31`）和动作面 `/api/v1/content/actions/official.*`（`crates/features/content/src/http.rs:93-136`，挂载于 `server/src/content_mount.rs:115`）。矩阵只搜了 `server/src/**`，漏了合并进同一 Router 的 `crates/**`。
5. **「桌面标 IMPLEMENTED 但服务端无对应契约」集中在本地投影类动作**：`messaging.conversations.list` 桥只读本地 SQLite、服务端无 `GET /api/conversations`（`ui/src-tauri/src/core_bridge/messaging.inc:406-430`；全仓无该路由）；`conversation.pin/mute` 桥只写本地 KV（`messaging.inc:22-39`）；`messaging.draft.*` 桥本地 KV、服务端仅有朋友圈草稿 `/api/moments/drafts`（`crates/platform/src/moments.rs:24-26`）。这些在桌面矩阵里标「真实」，但**多端不同步、服务端无权威态**。
6. **占位式实现是「诚实 501」而非假成功**：通话 G09（`server/src/calls_mount.rs:35-50,69`）、生活服务供应商（`server/src/providers_mount.rs:42-47,68`）、小程序安装/包体（`server/src/mini_mount.rs:324-340`）、短信/密钥轮换（`server/src/identity_mount.rs:461,488-490`）均先鉴权再返回稳定错误码；但也有**恒成功空响应**（`DELETE /api/mini-installs/{app_id}` 无论是否存在都返 `{}`，`server/src/mini_mount.rs:301-319`）和**本地 JSON 文件充当服务端目录**（`GET /api/miniapps`，`mini_mount.rs:345` + `mini_mount.rs:365-373`）。
7. **可观测性偏弱**：有 `/metrics`（admin token 门控，`server/src/feature_apps.rs:63-70,167-171`）、有 opt-in 命令审计中间件（`crates/platform/src/audit_mw.rs:23-69`，仅当请求带 `X-Wxlike-Command` 头才落库）、有结构化 `tracing`（`server/src/main.rs:39-44`）；**无请求 id 中间件、无全量访问日志、无分布式 trace、无管理操作审计全覆盖**。

---

## 1. 现状架构图

### 1.1 请求 → 路由 → handler → 领域服务 → 存储（标注横切关注点）

```mermaid
flowchart TD
    C[桌面/Android/CLI 客户端] -->|HTTPS + Bearer token| EDGE[axum Router 组合根<br/>server/src/feature_apps.rs:50-116]
    C -->|WebSocket /ws| WS[server/src/routes/ws.rs:69]
    C -->|QUIC/Hub 信封| HUB[crates/net mq_hub]

    subgraph EDGE_LAYERS[组合根与中间件]
        M1[risk_mw 写接口风控<br/>crates/platform/src/risk_mw.rs:122-152<br/>最外层 layer, lib.rs:508-511]
        M2[audit_mw 命令审计 opt-in<br/>crates/platform/src/audit_mw.rs:23-69<br/>lib.rs:504-507]
        M3[Authed / AdminAuth 提取器<br/>crates/platform/src/auth.rs:84-190]
    end

    EDGE --> M1 --> M2 --> M3

    subgraph ROUTES[路由分组]
        R1[消息/历史 server/src/history/mod.rs:72-77]
        R2[平台身份/用户/会话 crates/platform/src/users.rs:22-30 等]
        R3[好友/群/社区 groups.rs friends.rs relations.rs]
        R4[钱包/密聊/媒体/通知 wallet.rs secret.rs media.rs]
        R5[G05 内容/收藏/搜索 content/favorites/search_mount.rs]
        R6[G07/G09/小程序/AI calls/providers/mini/ai_mount.rs]
        R7[运维 /health /metrics /endpoints feature_apps.rs:62-75]
    end

    M3 --> R1 & R2 & R3 & R4 & R5 & R6 & R7

    R1 --> H1[history/handlers.rs<br/>authorize_conv→may_read_conv]
    R2 --> H2[users/sessions/identity_mount]
    R3 --> H3[groups/friends domain 层]
    R4 --> H4[wallet/secret/media domain]
    R5 --> H5[wxlike_content/favorites/search feature crate]
    R6 --> H6[诚实 501 / 真实域]

    H1 --> D1[Platform::may_read_conv<br/>domain/media.rs:300-340]
    H1 --> HUB
    H3 --> D2[domain/groups.rs assert_manager/owner<br/>domain/read.rs assert_conv_participant]
    H4 --> D3[domain/wallet.rs 事务+幂等]

    subgraph STORE[存储]
        DB1[(平台 SQLite<br/>users/sessions/groups/friends/wallet/idempotency<br/>db/schema.rs + storage/migrate.rs 13 步版本迁移)]
        DB2[(归档 SQLite core Store<br/>messages 全局 seq AUTOINCREMENT<br/>core/src/store.rs:74-105)]
        DB3[(信箱 SQLite message Store<br/>owner_seq 会话内序号<br/>message/src/store/tx.rs)]
        DB4[(G05 g05.db 内容/收藏<br/>content_mount.rs:54-108)]
        DB5[(mini-state.json 本地控制面<br/>mini_mount.rs:365-373)]
        FS[(本地媒体/附件盘<br/>media feature + media_mount)]
    end

    D1 --> DB1
    D2 --> DB1
    D3 --> DB1
    H1 --> DB2
    H1 --> DB3
    H5 --> DB4
    H6 --> DB5
    H4 --> FS
    HUB --> DB2
    HUB --> DB3
```

**横切关注点落点**

| 关注点 | 位置 | 现状 |
|---|---|---|
| 鉴权 | `Authed`（`crates/platform/src/auth.rs:84-151`）、`AdminAuth/AdminAuthSession`（`auth.rs:153-190`）、server 侧 `actor_or_response`/`actor_of_checked`（`server/src/mount_common.rs`） | 会话 token 统一解析；admin 用 `x-admin-token`；**两套身份栈并存**（平台 `/api/login` 与 identity `/api/login/challenge`，见 §9） |
| 资源归属 | `Platform::may_read_conv`（`crates/platform/src/domain/media.rs:300-340`）、`assert_conv_participant`（`crates/platform/src/domain/read.rs:132,159,178`）、群 `role_of/is_member/assert_manager/assert_owner`（`crates/platform/src/domain/groups.rs`） | 消息/会话/群/密聊/钱包/媒体主链路有校验；长尾见 §4 |
| 幂等 | 消息 `idempotent_msg_id`（`server/src/history/model.rs:156`）；群 `idempotency` 表（`crates/platform/src/db/schema.rs:13-18`）；钱包 `wallet_idem`（`crates/platform/src/domain/wallet.rs:218-248`）；G05 动作面透传 | 维度/TTL/事务性不一致，见 §5 |
| 事务边界 | 钱包转账/红包 `with_tx`（`domain/wallet.rs:267-279`）；信箱 seq 分配（`message/src/store/tx.rs`）；平台迁移（`storage/migrate.rs:113-116`）；**消息归档+信箱镜像非事务**（`net/src/mq_hub/delivery.rs:214-225`）；core 归档 conv upsert+message insert 非事务（`core/src/store.rs:164-213`） | 见 §5、§3 |
| 缓存 | 群成员内存缓存 `group_cache`（`crates/platform/src/domain/groups.rs:335-363`，写后 `invalidate_group`）；媒体对象缓存（feature crate）；**无通用 HTTP 缓存层、无 Redis** | 多实例部署时群缓存仅本地失效，见 S-18 |
| 日志 | `tracing`（`server/src/main.rs:39-44`）；审计表 `audit`（`audit_mw.rs:63-67`）；钱包/幂等 replay 有 `tracing::info!`（`domain/wallet.rs:596`） | 无请求 id、无访问日志中间件、审计 opt-in，见 S-22 |
| 限流/风控 | 平台写口外层 `risk_mw::gate`（`risk_mw.rs:122-152`，`lib.rs:508-511`）；identity 登录桶 DB 支持、失败 503（`server/src/identity_mount.rs:519-569`）；step-up 5 次/5 分钟（`risk_mw.rs:336` 注释） | 平台 `/api/login` 限流依赖 risk 引擎，阈值未在本审计逐行核实 [未验证] |

### 1.2 模块依赖图（`server/src/*` 域之间 + 关键 crate）

```mermaid
flowchart LR
    subgraph SRV[server/src 组合层]
        MAIN[main.rs<br/>启动/密钥校验]
        APP[feature_apps.rs<br/>build_app 唯一组合根]
        STACK[stack/mod.rs<br/>HistoryDeps/Hub 装配]
        HM[history/<br/>消息/历史]
        IDM[identity_mount.rs<br/>G02 身份双轨]
        MM[media_mount.rs]
        CM[calls_mount.rs]
        PM[providers_mount.rs]
        MINI[mini_mount.rs + mini_runtime.rs]
        CMM[content_mount.rs]
        FAV[favorites_mount.rs]
        SRCH[search_mount.rs]
        COM[commerce_mount.rs]
        DISC[discover_mount/ catalog+discovery]
        WD[withdrawal_mount.rs]
        AI[ai_mount.rs]
        RT[routes/<br/>ws/dev/presence]
        MC[mount_common.rs]
    end

    APP --> MAIN
    APP --> HM & IDM & MM & CM & PM & MINI & CMM & FAV & SRCH & COM & DISC & WD & AI & RT
    APP --> STACK
    HM --> STACK
    HM --> MC
    IDM --> MC
    MM --> MC
    CM --> MC
    PM --> MC
    MINI --> MC
    CMM --> MC
    FAV --> MC
    SRCH --> MC
    COM --> MC
    DISC --> MC
    WD --> MC
    AI --> MC

    subgraph CRATES[crates 共享库]
        PLAT[wxlike_platform<br/>身份/群/好友/钱包/密聊/审计]
        CORE[wxlike_core<br/>归档 Store/类型]
        MSG[wxlike_message<br/>信箱/seq]
        NET[wxlike_net<br/>mq_hub/WS/prometheus]
        FEAT[features/*<br/>media/content/favorites/search/...]
        VID[wxlike_video]
        CAT[wxlike_service_catalog]
    end

    HM --> PLAT & CORE & MSG & NET
    IDM --> PLAT
    MM --> FEAT
    CMM --> FEAT
    FAV --> FEAT
    SRCH --> FEAT
    COM --> FEAT
    DISC --> FEAT
    WD --> FEAT
    AI --> FEAT
    CM --> PLAT
    PM --> PLAT
    MINI --> PLAT
    APP --> PLAT & FEAT & VID & CAT & NET
    PLAT --> CORE
    PLAT --> MSG
    NET --> CORE & MSG
    FEAT --> PLAT
    FEAT --> CORE
```

**环判定**

- `server/src` 内部：**未见模块环**。`feature_apps.rs` 是唯一组合根，单向 `merge` 各 mount；各 mount 只依赖 `mount_common` 与外部 crate，不互相 `mod`。
- crate 间：`platform → core/message`、`net → core/message`、`features/* → platform/core` 均为单向。**唯一显式环在 G05 特性内部**：`wxlike_content` 构造期需要 `FavoritesRevokePort`，而 `wxlike_favorites` 又需要 content 权威端口；`server/src/content_mount.rs:159-181` 用 `Arc<OnceLock<Favorites>>` 晚绑定 `bind()` 打破构造期环，运行期 `revoke_object` 透传同一 SQLite 连接以保证「删帖→撤收藏」同事务（`content_mount.rs:183-195`）。这是**受控的依赖倒置**，不是未处理环。
- 注意：`server/src/history` 同时依赖 `platform`（鉴权）、`core`（归档）、`message`（信箱）、`net`（hub），是 server 侧耦合最重的域，也是一致性问题的交汇点（§5）。

---

## 2. 路由契约总表（宁全勿漏）

> 鉴权列：**匿名**=无 `Authed`/`actor_or_response`；**登录**=仅校验 token 有效；**成员**=登录 + 资源归属校验；**管理员**=`x-admin-token`（`crates/platform/src/auth.rs:171-190`）。
> 注：静态 `x-admin-token` 契约下 `x-admin-actor` 只是审计署名，平台**不做密码学验真**（`AdminAuth` 仅清洗形状），不得用于授权；真防伪需 identity 签名 Admin 会话（`AdminAuthSession`，见 `docs/adminx.md` §2 信任边界）。
> 幂等列：**键**=支持 `Idempotency-Key`/body `idempotency_key`；**无**=读或无幂等；**501**=占位。
> 证据为路由注册行；handler 细节见 §3/§4/§5。方法以注册解析为准（脚本解析 399 个 `.route(` 注册点，含未在 `build_app` 装配的 crate 测试/子模块；下表只列 `feature_apps.rs:83-116` 实际合并面 + 平台 Router 合并面）。

### 2.1 消息 / 历史 / 会话已读（`server/src/history/mod.rs:72-77`；`crates/platform/src/read.rs:18-20`）

| Method | Path | 鉴权 | 请求体 / 关键参数 | 响应体 | 幂等 | 证据 |
|---|---|---|---|---|---|---|
| GET | `/api/history/{conv_id}` | 成员 | query `limit,before_seq` | `{conv_id,messages[],next_before_seq}` | 无（读） | `server/src/history/mod.rs:72`；`handlers.rs:28-78` |
| POST | `/api/conv/{conv_id}/send` | 成员 | `{body,kind?,media_id?,quote_of?,idempotency_key?}` | `{msg_id,conv_id,accepted:true}`（**无 seq**） | 键（派生 msg_id） | `history/mod.rs:73`；`handlers.rs:185-282`；`model.rs:156` |
| POST | `/api/conv/{conv_id}/recall` | 成员+作者 | `{msg_id}` | 撤回结果 JSON | 无（状态机） | `history/mod.rs:74`；`handlers.rs:289` |
| POST | `/api/conv/{conv_id}/forward` | 成员（源+目标双校验） | `{from_conv_id,msg_ids[],target_conv_ids[],idempotency_key}` | `{created}` | 键 | `history/mod.rs:75`；`handlers.rs:330-439` |
| GET | `/api/conv/{conv_id}/msg/{msg_id}` | 成员 | path | 单条消息 JSON | 无 | `history/mod.rs:76`；`handlers.rs:447-483` |
| GET | `/api/search/messages` | 登录（按允许会话过滤） | query `q,conv_id?,limit,before` | 消息数组 | 无 | `history/mod.rs:77`；`handlers.rs:486-518` |
| GET | `/api/conv/{conv}/unread` | 成员 | path | `{unread}`（直聊/群当前恒 0，见 S-09） | 无 | `crates/platform/src/read.rs:18`；`domain/read.rs:12-14` |
| POST | `/api/conv/{conv}/read` | 成员 | `{upto_seq?}` | 已读游标 | 无（幂等写） | `read.rs:19`；`domain/read.rs:132` |
| GET | `/api/conv/{conv}/sync` | 成员 | query `since_seq?` | 增量消息 | 无 | `read.rs:20`；`domain/read.rs:159,178` |

> 注意：**不存在** `GET /api/conv/{conv}/messages` 与 `GET /api/conversations`（全仓 grep 无注册，见 §6 假真实现）。桌面 `messaging.messages.page` 实际打 `/api/history/{conv_id}`。

### 2.2 身份 / 用户 / 会话 / 设备（`crates/platform/src/users.rs:22-30`、`sessions.rs:18-23`、`devices.rs:18-19`、`qr_login.rs:33-38`、`recovery.rs:18-20`、`account.rs:23-38`、`identity_mount.rs:84-110`）

| Method | Path | 鉴权 | 请求体 | 响应体 | 幂等 | 证据 |
|---|---|---|---|---|---|---|
| POST | `/api/register` | 匿名（risk 闸） | `{name,password,...}` | 用户视图 | 无 | `users.rs:22` |
| POST | `/api/login` | 匿名（risk 闸 + 验证码可选） | `{name,password}` | `{token,user,...}` | 无 | `users.rs:23`；`risk_mw.rs:122-152` |
| POST | `/api/logout` | 登录 | — | 结果 | 无 | `users.rs:30` |
| GET | `/api/me` | 登录 | — | 当前用户 | 无 | `users.rs:27` |
| PUT | `/api/profile` | 登录（actor 取自 token） | `{name?,avatar?,signature?}` | 更新后用户 | 无 | `users.rs:28` |
| GET | `/api/profile/{user_id}` | **匿名** | path | `{user_id,name,avatar}`（**无 signature**） | 无 | `users.rs:29`；`users.rs:285-298` |
| POST | `/api/2fa/enable` `/confirm` `/disable` | 登录 | TOTP 相关 | 结果 | 无 | `users.rs:24-26` |
| GET | `/api/sessions` | 登录 | — | 会话列表 | 无 | `sessions.rs:18` |
| POST | `/api/sessions/refresh` | 登录 | refresh token | 新 token | 无 | `sessions.rs:19` |
| POST | `/api/sessions/step-up` | 登录 | 口令 | 提权会话 | 无 | `sessions.rs:20` |
| POST | `/api/sessions/{sid}/revoke` | 登录（需校验属主，见 §4） | path | 结果 | 无 | `sessions.rs:21` |
| POST | `/api/sessions/revoke-others` | 登录 | — | 结果 | 无 | `sessions.rs:22` |
| POST | `/api/devices/{device_id}/revoke` | 登录 | path | 结果 | 无 | `sessions.rs:23` |
| GET/POST | `/api/devices` | 登录 | 设备注册 | 设备列表/结果 | 无 | `devices.rs:18-19` |
| POST | `/api/qr/tickets` | 匿名 | — | `{ticket_id,qr_content,expires_at}` | 无 | `qr_login.rs:33` |
| GET | `/api/qr/tickets/{ticket_id}` | 匿名（凭 ticket） | — | 状态 | 无 | `qr_login.rs:34` |
| POST | `/api/qr/tickets/{ticket_id}/scan` | 登录（手机端） | — | 结果 | 无 | `qr_login.rs:35` |
| POST | `/api/qr/tickets/{ticket_id}/approve` | 登录 | — | 结果 | 无 | `qr_login.rs:36` |
| POST | `/api/qr/tickets/{ticket_id}/reject` | 登录 | — | 结果 | 无 | `qr_login.rs:37` |
| POST | `/api/qr/tickets/{ticket_id}/exchange` | 匿名（PKCE） | `{code_verifier}` | token | 无 | `qr_login.rs:38` |
| POST | `/api/captcha` | 匿名 | — | 验证码挑战 | 无 | `recovery.rs:18` |
| POST | `/api/recovery/code` | 匿名 | `{account}` | 结果（不回显码） | 无 | `recovery.rs:19` |
| POST | `/api/recovery/reset` | 匿名（凭码） | `{account,code,new_password}` | 结果 | 无 | `recovery.rs:20` |
| GET/PUT | `/api/preferences` | 登录 | 偏好 JSON | 偏好 | 无 | `account.rs:23` |
| GET | `/api/preferences/sync` | 登录 | — | 同步偏好 | 无 | `account.rs:27` |
| POST | `/api/account/step-up` | 登录 | 口令 | 提权 | 无 | `account.rs:31` |
| POST | `/api/account/export` | 登录 | — | `{job_id}` | 无 | `account.rs:32` |
| GET | `/api/account/export/{job_id}` | 登录 | — | 任务状态 | 无 | `account.rs:33` |
| POST | `/api/account/export/{job_id}/link` | 登录 | — | 下载链接 | 无 | `account.rs:34` |
| GET | `/api/account/export/download/{token}` | 匿名（一次性 token） | — | 文件流 | 无 | `account.rs:35` |
| GET | `/api/account/jobs` | 登录 | — | 任务列表 | 无 | `account.rs:36` |
| POST | `/api/account/jobs/{job_id}/cancel` | 登录 | — | 结果 | 无 | `account.rs:37` |
| POST | `/api/account/delete` | 登录（step-up） | 口令 | 注销结果 | 无 | `account.rs:38` |
| GET | `/api/audit/self` | 登录 | query `limit` | 本人审计行 | 无 | `lib.rs:501`；`audit_mw.rs` |
| POST | `/api/login/challenge` `/api/v1/identity/login/challenge` | 匿名 | `{account,...}` | challenge | 无 | `identity_mount.rs:88-89` |
| POST | `/api/login/verify` `/api/v1/identity/login/verify` | 匿名 | `{challenge_id,code}` | token | 无 | `identity_mount.rs:90-91` |
| POST | `/api/login/resend` | 匿名（限流） | — | 结果 | 无 | `identity_mount.rs:92-93` |
| GET | `/api/login/methods` | 匿名 | — | 可用登录方式 | 无 | `identity_mount.rs:84` |
| POST | `/api/keys/rotate` | 登录 | `{device_id,reason,bundle}` | `{device_id,epoch,rotated}` | 200/400/404/409/500 | `identity_mount/sms.rs::keys_rotate`（#684 3B-2a） |
| POST | `/api/qr/login` `/scan` `/bind` `/refresh` | 混合（见各 handler） | QR 登录 | 结果 | 无 | `identity_mount.rs:97-100` |
| POST | `/api/qr/login/{id}/approve` `/reject` `/bind` `/refresh` `/exchange` | 混合 | — | 结果 | 无 | `identity_mount.rs:101-105` |
| GET | `/api/qr/login/{challenge_id}` | 匿名 | — | 状态 | 无 | `identity_mount.rs:106` |
| POST | `/api/auth/refresh` | 匿名（refresh token） | `{refresh_token}` | 新 access+refresh（旋转） | 无 | `identity_mount.rs:108,996` |
| POST | `/api/privacy/evaluate` | 登录 | 隐私评估入参 | 评估结果 | 无 | `identity_mount.rs:110` |

### 2.3 好友 / 关系 / 拉黑 / 陌生人（`crates/platform/src/friends.rs:19-27`、`relations.rs:19-37`）

| Method | Path | 鉴权 | 请求体 | 响应体 | 幂等 | 证据 |
|---|---|---|---|---|---|---|
| POST | `/api/friends/requests` | 登录 | `{to_uid,message}` | 请求 | 无 | `friends.rs:19` |
| POST | `/api/friends/requests/{req_id}/accept` | 登录（收件人） | — | 结果 | 无 | `friends.rs:20` |
| POST | `/api/friends/requests/{req_id}/decline` | 登录（收件人） | — | 结果 | 无 | `friends.rs:21` |
| GET | `/api/friends/requests/incoming` | 登录 | — | 入站请求 | 无 | `friends.rs:22` |
| GET | `/api/friends/requests/outgoing` | 登录 | — | 出站请求 | 无 | `friends.rs:23` |
| GET | `/api/friends` | 登录 | query `query,star,tag` | 好友列表 | 无 | `friends.rs:24` |
| GET | `/api/friends/changes` | 登录 | query `since` | 增量 | 无 | `friends.rs:25` |
| PUT | `/api/friends/{user_id}/remark` | 登录（好友关系） | `{remark}` | 结果 | 无 | `friends.rs:26` |
| DELETE | `/api/friends/{user_id}` | 登录（好友关系） | — | 结果 | 无 | `friends.rs:27` |
| GET | `/api/blocks` | 登录 | — | 黑名单 | 无 | `relations.rs:19` |
| PUT | `/api/blocks/{uid}` | 登录 | `{blocked:true}` | 结果 | 无 | `relations.rs:20` |
| DELETE | `/api/blocks/{uid}` | 登录 | — | 结果 | 无 | `relations.rs:21` |
| POST | `/api/stranger/messages` | 登录 | `{to_uid,body}` | 结果 | 无 | `relations.rs:22` |
| GET | `/api/stranger/requests` | 登录 | — | 陌生人请求 | 无 | `relations.rs:23` |
| POST | `/api/stranger/requests/{id}/accept` | 登录 | — | 结果 | 无 | `relations.rs:24` |
| POST | `/api/stranger/requests/{id}/decline` | 登录 | — | 结果 | 无 | `relations.rs:28` |
| PATCH | `/api/friends/{user_id}` | 登录（好友） | `{star?,tag?,remark?}` | 结果 | 无 | `relations.rs:32` |
| GET/PUT | `/api/settings/strangers` | 登录 | 陌生人策略 | 策略 | 无 | `relations.rs:36-37` |

### 2.4 群 / 社区 / 频道（`crates/platform/src/groups.rs:19-32`、`groups_admin.rs:19-40`、`communities.rs:17-44`、`perms.rs:20-24`）

| Method | Path | 鉴权 | 请求体 | 响应体 | 幂等 | 证据 |
|---|---|---|---|---|---|---|
| POST | `/api/groups` | 登录 | `{name,member_ids[]}` + `Idempotency-Key` | `{group_id,members}` | **键（全局表，无 user 前缀，见 S-04）** | `groups.rs:19`；`domain/groups.rs:76-94,123-157` |
| GET | `/api/groups/mine` | 登录 | — | 我的群 | 无 | `groups.rs:20` |
| GET | `/api/groups/{group_id}` | **成员** | — | 群资料（含 my_role） | 无 | `groups.rs:21`；`groups.rs:307-336` |
| POST | `/api/groups/{group_id}/members` | **管理员** | `{user_ids[]}` + key | `{added}` | 键（带 user 前缀） | `groups.rs:22`；`groups.rs:107-166` |
| GET | `/api/groups/{group_id}/members` | **成员** | — | 成员列表 | 无 | `groups.rs:24`；`groups.rs:343-363` |
| POST | `/api/groups/{group_id}/leave` | 成员 | — | 结果 | 无 | `groups.rs:25` |
| DELETE | `/api/groups/{group_id}/members/{user_id}` | **群主**（admin 不可踢，见 S-12） | — | `{removed}` | 无 | `groups.rs:26`；`domain/groups.rs:274` |
| PUT | `/api/groups/{group_id}/remark-mine` | **成员**（SQL 带 user_id） | `{remark}` | 结果 | 无 | `groups.rs:30`；`domain/groups.rs:317-324` |
| PUT | `/api/groups/{group_id}/visibility` | **管理员** | `{visibility}` | 结果 | 无 | `groups.rs:31` |
| POST | `/api/groups/{group_id}/dissolve` | **群主** | — | 结果 | 无 | `groups.rs:32` |
| PUT/GET | `/api/groups/{group_id}/announcement` | 写=管理员；读=成员 | `{text,media_id?}` | 204 / `{text,...}` | 无 | `groups_admin.rs:19-20`；`groups_admin.rs:50-87` |
| PUT/DELETE | `/api/groups/{group_id}/mute/{uid}` | 管理员 | `{until_ms}` | 204 | 无 | `groups_admin.rs:21-22`；`groups_admin.rs:95-123` |
| PUT/GET | `/api/groups/{group_id}/mute-all` | 写=管理员；读=成员 | `{on}` | 204 / `{all_muted}` | 无 | `groups_admin.rs:23-24`；`groups_admin.rs:130-166` |
| PUT | `/api/groups/{group_id}/approval` | 管理员 | `{on}` | 204（**无 GET 读口**，见 S-13） | 无 | `groups_admin.rs:25`；`groups_admin.rs:178-189` |
| POST | `/api/groups/{group_id}/invites` | 管理员 | `{ttl_ms}` | `{token,...}` | 无 | `groups_admin.rs:26`；`groups_admin.rs:191-202` |
| POST | `/api/groups/join/{token}` | 登录 | path token | `{state}`（直接入群/待审批） | 无 | `groups_admin.rs:27`；`groups_admin.rs:204-214` |
| GET | `/api/groups/{group_id}/join-requests` | 管理员 | — | `{requests[]}` | 无 | `groups_admin.rs:28`；`groups_admin.rs:216-229` |
| POST | `/api/groups/{group_id}/join-requests/{uid}/approve` | 管理员 | — | 204 | 无 | `groups_admin.rs:32`；`groups_admin.rs:231-243` |
| POST | `/api/groups/{group_id}/join-requests/{uid}/reject` | 管理员 | — | 204 | 无 | `groups_admin.rs:36`；`groups_admin.rs:245-257` |
| POST | `/api/groups/{group_id}/mention-all` | 成员/管理员（域层） | `{text}` | `{text,all:true}` | 无 | `groups_admin.rs:40`；`groups_admin.rs:264-274` |
| POST/GET | `/api/communities` `/mine` | 登录 | 社区创建/列表 | 社区 | 无 | `communities.rs:17-18` |
| POST | `/api/communities/{id}/join` | 登录 | — | 结果 | 无 | `communities.rs:19` |
| GET | `/api/communities/{id}/members` | 成员 | — | 成员 | 无 | `communities.rs:20` |
| POST/GET | `/api/communities/{id}/channels` | 成员 | 频道 | 频道 | 无 | `communities.rs:21-22` |
| GET/POST | `/api/community/{id}/threads` | 成员 | 主题 | 主题 | 无 | `communities.rs:23-24` |
| POST/GET | `/api/channels/{id}/messages` | 成员 | 消息 | 消息 | 无 | `communities.rs:28-29` |
| POST | `/api/channels/{id}/messages/recall` | 作者/管理员 | `{msg_id}` | 结果 | 无 | `communities.rs:30` |
| POST/GET | `/api/channels/{id}/threads` | 成员 | — | 主题 | 无 | `communities.rs:34-35` |
| GET/POST/DELETE | `/api/channel/{id}/roles[/{user}]` | 管理员 | 角色 | 角色 | 无 | `communities.rs:36-38` |
| POST/GET | `/api/threads/{id}/messages` | 成员 | 消息 | 消息 | 无 | `communities.rs:39-40` |
| POST/PUT/DELETE | `/api/threads/{id}/subscribe` | 登录 | 订阅 | 结果 | 无 | `communities.rs:41-43` |
| GET | `/api/threads/{id}/subscribers` | 成员 | — | 订阅者 | 无 | `communities.rs:44` |
| GET/POST | `/api/communities/{id}/permissions` `/members/{user}/role` | 管理员 | 权限 | 结果 | 无 | `perms.rs:20-21` |
| DELETE | `/api/communities/{id}/members/{user}` | 管理员 | — | 结果 | 无 | `perms.rs:22` |
| PATCH/DELETE | `/api/channels/{id}` | 管理员 | 频道更新 | 结果 | 无 | `perms.rs:23-24` |

> **确认缺失**：`PUT /api/groups/{group_id}`（群改名）**不存在**——`groups.rs:19-32` 只有 `POST /api/groups` 与 `GET /api/groups/{id}`，对 `PUT` 该路径 axum 返回 405。桌面矩阵 §一.4 第 40 行已据此改判「未实现」，与代码一致。

### 2.5 钱包 / 红包 / 密聊 / 媒体 / 通知 / 状态 / 朋友圈 / 收藏 / 笔记 / 表情 / 视频 / 文章（`wallet.rs:21-26`、`secret.rs:19-22`、`media.rs:23-27`、`notification.rs:17-25`、`inbox.rs:17-18`、`status.rs:19-27`、`moments.rs:21-33`、`favorites.rs:20-27`、`notes.rs:20-25`、`stickers.rs:19-27`、`video_feed.rs:21-35`、`articles.rs:20-31`、`content_index.rs:20-22`、`report.rs:20-26`、`trust.rs:19-23`、`live.rs:19-25`、`call.rs:20-33`、`keys.rs:17-19`）

| Method | Path | 鉴权 | 关键请求体 | 响应 | 幂等 | 证据 |
|---|---|---|---|---|---|---|
| POST | `/api/wallet/transfer` | 登录 | `{to_uid,amount,memo}` + key | 账本结果 | 键（user 维度，事后落库，见 S-06） | `wallet.rs:21`；`domain/wallet.rs:218-248` |
| POST | `/api/wallet/redpacket` | 登录+会话可发 | `{amount,count,conv_id,memo}` + key | `{redpacket_id}` | 键（同上） | `wallet.rs:22`；`wallet.rs:113-162` |
| GET | `/api/wallet/redpacket/{id}` | 作者或会话成员 | — | 红包详情（非成员 404） | 无 | `wallet.rs:23`；`wallet.rs:192-221` |
| POST | `/api/wallet/redpacket/{id}/claim` | 登录+成员 | — | 领取结果 | 无（DB 唯一约束） | `wallet.rs:24` |
| GET | `/api/wallet/balance` | 登录 | — | 余额 | 无 | `wallet.rs:25` |
| GET | `/api/wallet/ledger` | 登录 | query `cursor,limit` | 流水 | 无 | `wallet.rs:26` |
| PUT/GET | `/api/secret/{conv}` | 成员（configure 委托域层） | `{ttl_ms,...}` | 密聊配置/状态 | 无 | `secret.rs:19-20`；`secret.rs:32-64` |
| GET | `/api/secret/{peer}/safety-number` | 登录（peer 维度） | — | 安全码 | 无 | `secret.rs:21` |
| PUT | `/api/secret/{peer}/verify` | 登录 | `{verified}` | 结果 | 无 | `secret.rs:22` |
| POST/GET | `/api/v1/uploads` `/api/v1/uploads/{id}/chunks` `/complete`；`POST /api/v1/objects/{id}/access`；`GET /api/v1/objects/{id}`（签名 capability） | 登录会话（签名下载为匿名 capability 例外） | 会话分片上传 / 取签名 URL / 下载字节 | 对象元数据/流 | 无 | `crates/features/media/src/http.rs`；`server/src/media_mount.rs`（#683 收口，旧 `/api/media` 三路由已删） |
| PUT/GET | `/api/notification-rules[/{conv_id}]` | 登录 | 通知规则 | 规则 | 无 | `notification.rs:17-25` |
| GET/POST | `/api/notifications` `/read` | 登录 | 已读 | 通知列表 | 无 | `inbox.rs:17-18` |
| POST/GET/DELETE | `/api/statuses[/{id}]` `/clear` `/background[/{id}]` `/react` | 登录 | 状态 | 状态 | 无 | `status.rs:19-27` |
| POST/GET | `/api/moments` `/feed` `/album` | 登录（可见性过滤） | 朋友圈 | 列表/发布 | 无（发布可加 key） | `moments.rs:21-23` |
| POST/GET/DELETE | `/api/moments/{id}` `/likes` `/comments` `/report` `/comments/{cid}` | 登录+作者/可见 | 点赞/评论 | 结果 | 无 | `moments.rs:27-33` |
| POST/GET/DELETE | `/api/moments/drafts[/{id}]` | 登录 | 草稿 | 草稿 | 无 | `moments.rs:24-26` |
| POST/GET/PUT/DELETE | `/api/favorites[/{id}]` `/objects` `/search` `/reorder` | 登录 | 收藏 | 收藏 | 无 | `favorites.rs:20-27` |
| POST/GET/PUT/DELETE | `/api/notes[/{id}]` `/autosave` | 登录 | 笔记 | 笔记 | 无 | `notes.rs:20-25` |
| POST/GET/DELETE | `/api/stickers/packs[/{id}]` `/install` | 登录 | 表情 | 表情 | 无 | `stickers.rs:19-24` |
| GET/PUT/DELETE | `/api/stickers[/{id}]` | 登录 | 表情 | 表情 | 无 | `stickers.rs:25-27` |
| GET/POST/DELETE | `/api/videos` `/feed` `/{id}` `/like` `/comments` `/report` `/review` | 登录（部分匿名播放） | 视频 | 视频 | 无 | `video_feed.rs:21-35` |
| POST/GET | `/api/video-creators/{id}/follow` | 登录 | 关注 | 结果 | 无 | `video_feed.rs:35-36` |
| POST/GET | `/api/video/callback` `/api/video/ref/{id}` | 回调签名/登录 | 转码回调 | 结果 | 无 | `video_refs.rs:17-18` |
| POST/GET/PUT/DELETE | `/api/publishers[/{id}]` `/follow` `/articles` | 登录（`publisher_articles` 用 `_authed`） | 公众号 | 公众号/文章 | 无 | `articles.rs:20-25`；`articles.rs:60-136` |
| POST/GET/PUT/DELETE | `/api/articles[/{id}]` `/read` `/react` | 登录（更新/删除限作者，域层） | 文章 | 文章 | 无 | `articles.rs:26-31` |
| GET | `/api/search/content` `/trends` `/scopes` | 登录 | 搜索 | 结果 | 无 | `content_index.rs:20-22` |
| POST/GET | `/api/reports` | 登录 | 举报/自查 | 工单 | 无 | `report.rs:21-22`（旧 `/api/admin/reports*` 管理路由 #683 R1 已移除；管理直调走嵌入式 admin 进程内 `ReportDesk`） |
| POST | `/api/moderation/check` | 登录 | 审核检查 | 结果 | 无 | `trust.rs:19`（旧 `/api/admin/moderation/*` 管理路由 #683 R1 已移除；管理直调走 `ModerationDesk` / `AdminOpsDesk`） |
| POST/GET | `/api/live/{channel}/start` `/stop` `/join` `/leave` `/danmaku` `/ingest/authorize` | 登录（ingest 签名） | 直播 | 结果 | 无 | `live.rs:19-25` |
| GET/POST | `/api/call/{conv}` `/start` `/join` `/leave` `/mute` `/mute-all` `/kick` `/lock` `/record` `/hand` `/transfer` `/egress` `/signal` | 登录+会话（旧信令面，与 G09 501 并存，见 S-15） | 通话信令 | 结果 | 无 | `call.rs:20-33` |
| POST/GET | `/api/keys` `/api/keys/{user_id}` | 登录（公钥发布/查询） | 密钥包 | 密钥 | 无 | `keys.rs:17-19` |
| — | 旧 `/api/admin/reconcile` 已随旧 platform 钱包栈删除 | — | — | — | — | #684：唯一账本对账走 `/api/v1/commerce/actions/reconcile.run` |

### 2.6 G05/G07/G09/小程序/AI/发现/媒体/提现/电商 动作面与运维（`server/src/*_mount.rs`）

| Method | Path | 鉴权 | 请求体 | 响应 | 幂等 | 证据 |
|---|---|---|---|---|---|---|
| POST | `/api/v1/content/actions/{action}` | 登录（`actor_or_response`） | `{action 对应 params}` | 域 dispatch JSON | 动作自管 | `content_mount.rs:115,126-153` |
| POST | `/api/v1/favorites/actions/{action}` | 登录 | 同上 | 收藏域 JSON | 动作自管 | `favorites_mount.rs:84` |
| POST | `/api/v1/search/actions/{action}` | 登录 | 同上 | 搜索域 JSON | 无 | `search_mount.rs:45` |
| POST | `/api/v1/commerce/actions/{action}` | 登录 | 电商动作 | 结果 | 动作自管 | `commerce_mount.rs:102` |
| POST | `/api/v1/commerce/webhooks/payment` `/api/payment/callback` | 签名回调（非会话） | 支付回调 | 确认 | 回调幂等 | `commerce_mount.rs:95-96` |
| GET | `/api/v1/commerce/callbacks/{operation_id}` | 登录 | — | 回调状态 | 无 | `commerce_mount.rs:103` |
| POST | `/api/v1/withdrawals` `/api/withdrawals[/{id}/status]` | 登录（只读投影，见 S-16） | 提现 | 提现单 | 无 | `withdrawal_mount.rs:37-39` |
| POST | `/api/v1/scan` `/scan/confirm` `/qr` | 登录 | 扫码 | 结果 | 无 | `discover_mount/discovery/mod.rs:111-113` |
| GET/POST | `/api/v1/nearby[ /opt-in /presence /block /report]` | 登录 | 附近的人 | 结果 | 无 | `discover_mount/discovery/mod.rs:114-121` |
| POST | `/api/v1/shake/start` `/{ticket_id}/join` `/{ticket_id}` `/{ticket_id}/cancel` `/proposals/{pid}/confirm` | 登录 | 摇一摇 | 结果 | 无 | `discover_mount/discovery/mod.rs:122-130` |
| POST | `/api/v1/utilities/actions/{action}` 等 5 个前缀 | 登录 | 任意 JSON（坏 JSON 400） | **501 `PROVIDER_NOT_CONFIGURED`** | 501 | `providers_mount.rs:42-47,51-77` |
| POST | `/api/calls` `/api/calls/{id}/accept|reject|cancel|end|hangup|keys/rotate|recording` | 登录 | JSON | **501 `CALL_*_NOT_CONFIGURED`** | 501 | `calls_mount.rs:35-43,55-73` |
| POST | `/api/devices/select` `/api/recordings/{id}/consent|stop` `/api/live/{id}/watch` | 登录 | JSON | **501** | 501 | `calls_mount.rs:45-50,76-85` |
| POST | `/api/v1/recognition/jobs` `/consent` `/data`；`/api/v1/translation` `/consent` `/data` | 登录 | AI 入参 | 无供应商→**503 `DEPENDENCY_UNAVAILABLE`** | 无 | `ai_mount.rs:147-162,185` |
| GET | `/api/miniapps` | 登录 | — | 本地 JSON 目录（可能空） | 无 | `mini_mount.rs:345` |
| GET | `/api/miniapps/{id}/releases` | 登录 | — | 版本列表 | 无 | `mini_mount.rs:346` |
| GET | `/api/miniapps/{id}/releases/{v}/package` | 登录 | — | **501** | 501 | `mini_mount.rs:347,334-340` |
| GET/POST | `/api/mini-grants`；DELETE `/api/mini-grants/{app_id}` | 登录（按 user 隔离内存 map） | 授权 | 授权列表/结果 | 无 | `mini_mount.rs:351-352` |
| POST | `/api/mini-installs` | 登录 | — | **501** | 501 | `mini_mount.rs:353,324-330` |
| DELETE | `/api/mini-installs/{app_id}` | 登录 | — | **恒 `{}`**（无记录也成功） | 无 | `mini_mount.rs:354,301-319` |
| GET | `/api/mini/catalog/search` `/recommend`；POST `/api/mini/package/inspect|verify` `/launch` `/install` | 登录（部分需根信任） | 小程序运行时 | 真实域/501 | 无 | `mini_runtime.rs:518-523,293-317` |
| POST | `/api/v1/uploads/{upload_id}/parts` `/parts/complete` | 登录 | 分片 | 上传状态 | 无 | `media_mount.rs:133-134` |
| GET | `/api/v1/media/capabilities`；POST `/api/v1/uploads` `/{id}/chunks|complete|cancel`；GET `/api/v1/uploads/{id}`；POST `/api/v1/objects/{id}/access|revoke`；GET `/api/v1/objects/{id}`；`/api/v1/files*`、`/shares*`、`/jobs*`、`/backups*`、`/cache/*`、`/platform/*` | 登录（媒体域自有 `auth` 提取器，`feat/media/src/http.rs:145,230-235`） | 媒体/备份 | 媒体 JSON/流 | 无 | `crates/features/media/src/http.rs:97-126` |
| GET | `/api/turn/credentials` | 登录 | — | `{username,password,ttl_seconds,uris}`；未配 secret→501 | 无 | `server/src/routes/dev.rs:28-36,40-75` |
| POST | `/api/dev/fund` | **管理员** + `WXLIKE_DEV_FAUCET=1` | `{user_id,amount}` | 204（每调用 ≤1e6） | 无 | `routes/dev.rs:113-137,163-194` |
| GET | `/api/presence/{user_id}` | 登录 | — | 在线状态 | 无 | `routes/presence.rs:14` |
| GET | `/ws` | 登录（WS 握手 token） | WebSocket | 事件流 | 无 | `routes/ws.rs:69` |
| GET | `/health` | 匿名 | — | 健康 | 无 | `feature_apps.rs:62` |
| GET | `/metrics` | **管理员 token**（未配则 404） | — | Prometheus 文本 | 无 | `feature_apps.rs:63-70,167-171` |
| GET | `/endpoints` | 匿名/登录（见 handler） | — | 端点发现 | 无 | `feature_apps.rs:75` |
| GET | `/app` `/app/` `/app/{*rest}` | 匿名（静态资源） | — | 桌面 Web 静态文件 | 无 | `web_static.rs:83-95` |

> 路由注册点脚本解析共 399 处（含 `crates/video`、`crates/service-catalog` 等），上表覆盖 `feature_apps.rs:83-116` 实际合并面与平台 Router 合并面；`crates/video/src/http/mod.rs:40-66`、`crates/service-catalog/src/http.rs:60-64` 等也经 `features.discover`/`wxlike_video::routes` 合并（`feature_apps.rs:88,110`），方法/路径以注册行为准，本审计未逐一展开其 handler 鉴权 [未逐行验证]。

---

## 3. 问题登记表

> ID 从 `S-01` 起。补丁债=是否需要在服务端补代码/迁移才能根治（区别于「桌面侧已兜底」）。

| ID | 现象 | 根因 | 影响 | 严重度 | 证据(文件:行) | 补丁债 | 根治方式 |
|---|---|---|---|---|---|---|---|
| S-01 | `GET /api/profile/{user_id}` 无 `Authed`，匿名可枚举任意用户 id 并取 name/avatar | 路由注册在 `users.rs:29`，handler `public_profile` 未加提取器 | 匿名用户枚举/头像爬取；当前仅公开字段，风险有限 | P2 | `crates/platform/src/users.rs:29`；`users.rs:285-298` | 是 | 加 `Authed` 或显式公开白名单 + 限流；返回字段最小化 |
| S-02 | 消息发送 HTTP 响应不含 seq/sent_at/body，重放响应与首次「业务体」不完全一致（仅 msg_id 同） | `send_ok` 只序列化三字段 | 客户端无法从发送响应拿到权威 seq，需回拉历史；重放语义靠客户端 DB 判重兜底 | P1 | `server/src/history/handlers.rs:165-171`；对比 `handlers.rs:264-282` | 是 | 发送/重放统一返回 `{msg_id,conv_id,seq,sent_at_ms,body,kind}`，seq 取自信箱 `seq_of` |
| S-03 | 归档库与信箱镜像非事务：`archive_content` 成功后 `mirror_content` 失败仅 `eprintln!`，不阻断投递 | `persist_content` 两步独立连接/独立提交，镜像失败被吞 | 信箱缺行→历史回退归档全局 rowid seq，游标语义混用；换设备/重装可能序号错乱 | P1 | `crates/net/src/mq_hub/delivery.rs:214-225`；回退 `server/src/history/handlers.rs:59-75` | 是 | 同库同事务写归档+信箱（或 outbox 补偿 + 对账），镜像失败进入重试/死信 |
| S-04 | 建群幂等表 `idempotency` 以裸 `key TEXT PRIMARY KEY` 存储，无 user 维度、无 TTL；`POST /api/groups` 直接用请求头原值 | 通用幂等表设计为全局键，`create_group` 未加 actor 前缀（对比加人接口有前缀） | 跨用户同 key 碰撞：B 复用 A 的 key 会重放 A 的 `{group_id,members}`，信息泄漏 + 错误幂等命中 | P1 | `crates/platform/src/db/schema.rs:13-18`；`crates/platform/src/domain/groups.rs:76-94,123-157`；handler `groups.rs:67-103` | 是 | 幂等键改为 `(user_id,key)` 复合主键 + TTL + 同参 hash；建群 key 加 `group.create:{user}:` 前缀 |
| S-05 | 钱包/红包幂等记录在业务事务**提交之后**才落库，注释自认崩溃窗口；并发同 key 两请求可同时 miss 并双写 | `replay_or_proceed` 前置查、`store_idem` 事后写，无唯一约束保护业务操作 | 进程在「扣款成功→写幂等」之间崩溃，重试重复扣款/重复发红包；并发双请求同理（红包 `create_redpacket` 先扣款后插幂等） | P0 | `crates/platform/src/domain/wallet.rs:218-222`（注释自认）、`wallet.rs:160`、`domain/wallet.rs:243-247,267-279,574-592` | 是 | 幂等行与业务写并入同一 `with_tx`，`(user_id,key)` 唯一约束 + 请求 hash，冲突返回 409；并发用唯一键/行锁串行化 |
| S-06 | 红包创建并发双请求无服务端互斥（同 S-05 的并发面），`wallet_idem` 唯一约束若存在也在业务之后 | 同上，幂等表不参与扣款事务 | 双发红包/双扣款（资金损失） | P0 | `crates/platform/src/wallet.rs:137-161`；`domain/wallet.rs:256-279` | 是 | 同 S-05；对 `(user_id,key)` 加唯一索引并在事务内先 `INSERT ... ON CONFLICT` 占位 |
| S-07 | 归档 `messages.seq` 是全局 `AUTOINCREMENT` rowid，非 per-conv；历史回退路径把它当会话游标返回 | `crates/core/src/store.rs:80`（`seq INTEGER PRIMARY KEY AUTOINCREMENT`）；空信箱回退 `message_json(row)` 用 `row.seq` | 空信箱老数据/镜像失败时，客户端拿到全局 seq 当会话序号，分页 `before_seq` 语义错乱、可能漏/重 | P1 | `crates/core/src/store.rs:80,89`；`server/src/history/handlers.rs:59-75`、`handlers.rs:482-483`；`history/model.rs:61-65` | 是 | 历史统一以信箱 `owner_seq` 为唯一游标；归档 seq 仅内部使用，不进响应；老数据一次性回填信箱 |
| S-08 | 消息归档 `append` 中 `conversations` upsert 与 `messages` insert 非事务，且 `seq=last_insert_rowid()` 全局 | `crates/core/src/store.rs:164-213` 两次 execute 无 `with_tx` | 消息插入失败时会话行已更新 `updated_at_ms`；seq 与 conv 无绑定，无法做 per-conv 单调保证 | P2 | `crates/core/src/store.rs:164-213` | 是 | 包进事务；会话 last_message/未读在同一事务更新（见 S-10） |
| S-09 | 直聊/群的未读数 `unread` 恒为 0：`conv_unread` 只查信箱，而直聊/群未镜像进信箱 | `domain/read.rs:12-14` 注释明确「direct/group 未镜像 mailbox → unread 恒 0」 | 桌面会话列表未读红点/未读总数在直聊/群上不准（依赖客户端本地镜像） | P1 | `crates/platform/src/domain/read.rs:12-14`；`read.rs:30-38` | 是 | 统一未读权威源（信箱 read cursor 覆盖所有 owner 类型），或在归档侧维护 per-conv 未读计数 |
| S-10 | 消息写入未在同一事务更新会话 `last_message`/未读数（归档表甚至无 last_message 列，仅 `conversations.updated_at_ms`） | `core` schema 无 last_message/unread 列（`store.rs:74-88`）；未读在信箱/客户端 | 会话列表排序/最后一条依赖客户端投影，多端不一致；无服务端权威会话摘要 | P1 | `crates/core/src/store.rs:74-88,164-213`；对比 `domain/read.rs` | 是 | 会话表加 `last_msg_id/last_msg_at/unread`，消息写入同事务 upsert；或明确信箱为唯一权威并补齐镜像 |
| S-11 | `GET /api/groups/{id}` 等群读口有成员校验，但 `POST /api/groups/{id}/mention-all` 等个别写口的域层鉴权未在本审计逐行核实 | handler 仅 `Authed` + 委托 `platform.mention_all` | 若域层未校验成员，非成员可触发全员提醒（骚扰/信息泄漏） | P2 | `crates/platform/src/groups_admin.rs:264-274`（委托）；域实现未逐行读 [未验证] | 是（待核实） | 补域层 `assert_member` 并加集成测试 |
| S-12 | 群成员移除仅群主可执行（`assert_owner`），管理员不能踢人；与桌面「群成员移除」能力预期不符 | `domain/groups.rs:274` `assert_owner`（`remove_member`） | 管理员无法移除成员，功能受限；桌面矩阵 §一.4 第 46 行标「桥/service 有但 UI 无入口」 | P2 | `crates/platform/src/domain/groups.rs:274`；`crates/platform/src/groups.rs:168-197` | 否（产品决策） | 明确角色矩阵：管理员可踢普通成员、不可踢群主；补 UI 入口 |
| S-13 | 入群审批开关 `PUT /api/groups/{id}/approval` 有写无读（无 GET approval），桌面 `settings.get` 只能回 `join_approval_readable=false` | `groups_admin.rs:25` 仅 PUT；`mute-all` 有 GET（:23-24） | 群设置弹窗无法回显审批开关当前值，用户无法确认状态 | P2 | `crates/platform/src/groups_admin.rs:25`；桌面矩阵 `docs/win-action-matrix.md` §一.4 第 41-42 行 | 是 | 加 `GET /api/groups/{id}/approval`（成员可读） |
| S-14 | 群改名 `PUT /api/groups/{id}` 缺失（405），桌面已 fail-closed 禁用 | `groups.rs:19-32` 无该路由；桥 `relations.inc:389-392` 显式 NotImpl | 群改名功能不可用（桌面标未实现，一致） | P1 | `crates/platform/src/groups.rs:19-32`；`docs/win-action-matrix.md` §一.4 第 40 行 | 是 | 补 `PUT /api/groups/{id}` + 群主/管理员鉴权 + 审计 + 群缓存失效 |
| S-15 | 通话域双轨并存：平台旧信令 `/api/call/{conv}/*`（`call.rs:20-33`）与 G09 诚实 501 `/api/calls/*`（`calls_mount.rs:35-50`）语义重叠 | 历史 G03 信令面与 G09 媒体平面未收敛 | 客户端可能误调旧面得到无媒体的「假通话」；契约混乱 | P1 | `crates/platform/src/call.rs:20-33`；`server/src/calls_mount.rs:35-50,91-117` | 是 | 统一通话契约（信令+媒体），下线或明确旧 `/api/call` 面状态 |
| S-16 | 提现 `/api/withdrawals` 为只读投影（`withdrawal_mount.rs:37-39`），无创建/审核写口；桌面若有提现动作会落空 | mount 仅 GET 三路由 | 提现申请不可用（需核实桌面是否调用） | P2 | `server/src/withdrawal_mount.rs:37-39` | 是（视产品） | 补创建/状态机/回调幂等，或在契约中标注只读 |
| S-17 | 通用 `idempotency` 表无 TTL、无 user 维度（同 S-04）；群建群幂等行永久保留 | `db/schema.rs:13-18` 仅 `created_at`，无清理任务 | 表无限增长；跨用户键碰撞（S-04） | P2 | `crates/platform/src/db/schema.rs:13-18`；`domain/groups.rs:88-94` | 是 | 复合键 + TTL 清理任务（参照钱包 `wallet_idem` 24h GC，`domain/wallet.rs:243-247`） |
| S-18 | 群成员缓存 `group_cache` 为进程内 `HashMap`，写后仅本地 `invalidate_group`；多实例部署缓存不一致 | `domain/groups.rs:335-363` | 多副本时 A 实例加人，B 实例仍用旧 roster 做鉴权/投递，可能漏消息或误判成员 | P1 | `crates/platform/src/domain/groups.rs:335-363`；`domain/groups.rs:153` | 是 | 缓存加版本号/短 TTL + 失效广播（pub/sub），或鉴权直查库 |
| S-19 | 历史搜索 `allowed_convs` 只扫描最近 500 个直聊会话（`MAX_DIRECT_CONV_SCAN=500`），群走另一路；超出部分不可搜 | `server/src/history/model.rs:27-32` | 活跃会话超过 500 的用户搜不到更早直聊消息 | P2 | `server/src/history/model.rs:27-32`；`handlers.rs:495` | 是 | 搜索改 SQL 索引/全文检索，不再全量扫描会话 |
| S-20 | 平台库迁移版本化（13 步、`schema_migrations` 事务，`storage/migrate.rs:23,37-116`），但 core 归档库用 `CREATE TABLE IF NOT EXISTS` + `ALTER TABLE ADD COLUMN` 无版本号 | `crates/core/src/store.rs:70-149`（`add_missing_columns`） | 归档库 schema 演进无版本/无回滚，老库升级靠逐列探测，易漏 | P2 | `crates/core/src/store.rs:70-149`；对比 `crates/platform/src/storage/migrate.rs:113-116` | 是 | core 库引入 `user_version`/迁移链，与平台库对齐 |
| S-21 | 无请求 id / 全量访问日志 / trace 传播；审计仅在带 `X-Wxlike-Command` 头时落库 | `audit_mw.rs:28-37`（无头直接 `next.run`）；`main.rs:39-44` 仅订阅 tracing | 线上排障无法串联一次请求的多表写入；管理操作审计可能漏（未带头） | P2 | `crates/platform/src/audit_mw.rs:23-69`；`server/src/main.rs:39-44` | 是 | 加 `X-Request-Id` 中间件 + 结构化访问日志（脱敏）+ 管理写操作强制审计 |
| S-22 | 日志可能含 PII：钱包 replay 记录 `user`（`domain/wallet.rs:596`）、TURN 签发记录 `user`（`routes/dev.rs:65`）、faucet 记 `user_id/amount`（`routes/dev.rs:182-186`）；无统一脱敏 | 多处 `tracing::info!` 直接打 user id | 日志泄露用户标识/资金行为；无 PII 分级 | P3 | `crates/platform/src/domain/wallet.rs:596`；`server/src/routes/dev.rs:65,182-186` | 否（规范） | 统一日志字段与脱敏策略，敏感参数不打明文 |
| S-23 | 两套身份/登录/刷新栈并存：平台 `/api/login`+`/api/sessions/refresh`（`users.rs:23`、`sessions.rs:19`）与 identity `/api/login/challenge`+`/api/auth/refresh`（`identity_mount.rs:88,108`） | 历史 G02 与新 G02 身份轨并行未收敛 | 客户端契约双轨、token 形态/过期/撤销行为可能不一致，维护成本高 | P1 | `crates/platform/src/users.rs:22-30`；`server/src/identity_mount.rs:84-110` | 是 | 统一身份域与 token 签发/刷新/撤销，旧轨退役时间表 |
| S-24 | `GET /api/miniapps` 数据源是本地 `mini-state.json`（`MiniService` HashMap 持久化），非服务端权威目录；`DELETE /api/mini-installs/{app_id}` 无记录也返 `{}` | `mini_mount.rs:345,365-373`；`mini_mount.rs:301-319` | 多实例/多设备安装态不一致；删除恒成功掩盖「本就未安装」 | P2 | `server/src/mini_mount.rs:301-319,345,365-373` | 是 | 安装态落平台库按 user 持久化；删除返回 `{removed:bool}` 与 404 语义 |
| S-25 | 桌面矩阵 §一.6 第 80 行「server/src 无 official/publisher 路由」事实过时：服务端在 `crates/platform` 与 `crates/features/content` 已实现 | 矩阵搜索范围仅 `server/src/**`，漏合并进同一 Router 的 `crates/**` | 误导重构/缺口判断（把已实现当缺失） | P2 | `docs/win-action-matrix.md` §一.6；`crates/platform/src/articles.rs:20-31`；`crates/features/content/src/http.rs:93-136`；`server/src/content_mount.rs:115` | 否（文档） | 矩阵核对命令覆盖 `server/src` + `crates/platform` + `crates/features`，并区分「服务端有/桌面 UI 无入口」 |
| S-26 | 桌面 `messaging.conversations.list` 标「真实」但服务端无列表路由，桥读本地 SQLite 投影；pin/mute/draft 同为本地 KV | `messaging.inc:406-430`、`messaging.inc:22-39`、草稿 `messaging.inc:337-345`（矩阵证据） | 多端会话列表/置顶/免打扰/草稿不同步；桌面「真实」掩盖服务端契约缺失 | P1 | `ui/src-tauri/src/core_bridge/messaging.inc:406-430,22-39`；全仓无 `/api/conversations`、无 `/api/conv/{id}/draft` | 是 | 服务端补会话列表/置顶/免打扰/草稿权威契约（见 §8、§9） |
| S-27 | 群二维码服务端缺失（仅管理员邀请 token `POST /api/groups/{id}/invites`），桌面 STUBBED | 无二维码载荷/内容接口 | 群二维码功能不可用（桌面已诚实 NotImpl） | P2 | `crates/platform/src/groups_admin.rs:26`；`ui/src-tauri/src/core_bridge/support_state.inc:1181-1182` | 是 | 基于邀请 token 生成二维码载荷接口（或前端生成），明确有效期/权限 |
| S-28 | `app.update.check` 无服务端发布源，桌面 STUBBED；`POST /api/mini-installs` 501 | 无更新清单/发布源；小程序二进制流式核心未接 | 应用内更新/小程序安装不可用（诚实占位，非假成功） | P2 | `ui/src-tauri/src/core_bridge/support_state.inc:1183-1185`；`server/src/mini_mount.rs:324-330` | 是 | 补发布清单（版本/签名/增量）与安装流式链路，或在契约中明确不支持 |
| S-29 | 媒体/附件存储为本地盘 + feature crate 自有鉴权，路径穿越校验未在本审计逐行核实 | `crates/features/media/src/http.rs:97-126`；`server/src/media_mount.rs` 薄适配 | 若对象 key 拼接未规范化，存在路径穿越/越权读风险（未验证） | P1 | `crates/features/media/src/http.rs:103-105,230-235`；`server/src/media_mount.rs:133-134` | 是（待核实） | 审计对象存储 key 生成与 `Path::join` 规范化、下载归属校验，补越权测试 |
| S-30 | 集成测试以 `Platform::in_memory()` 为主（`server/tests/commerce_actions.rs:450`、`mini_mount.rs:21`），真实 SQLite/迁移/并发事务覆盖有限；CI server job 主要是 Docker 冒烟 | `server/tests/` 19 文件；`ci/jobs/server/job.yml`（build+smoke）；`ci/jobs/build/job.yml` 有 `cargo test` 与 `pg_platform_tests.sh` | 并发双写、跨表事务、迁移升级、IDOR 回归缺乏自动化网 | P2 | `server/tests/commerce_actions.rs:450`；`ci/jobs/server/job.yml`；`ci/jobs/build/job.yml` | 是 | 补真实文件库 + 并发幂等/IDOR/迁移升级集成测试（见 §8.6） |
| S-31 | 建群多表写入（group + owner member + 多个成员行）未见显式事务包裹，中途失败留半成品；随后信箱成员快照同步失败仅 `eprintln!` 不回滚 | `create_group` 内多次 `insert_*` 后 `drop(c)`，无 `with_tx`；`sync_mailbox_members` 失败吞掉（`domain/groups.rs:96-115,141-156`） | 建群中途失败产生无成员/无信箱快照的脏群；成员变更与信箱快照最终一致依赖下次变更重置 | P2 | `crates/platform/src/domain/groups.rs:141-156`；`crates/platform/src/domain/groups.rs:96-115` | 是 | 群+成员写入包进同一事务；信箱快照同步改为事务后 outbox/重试，失败可补偿 |

---

## 4. 越权 / IDOR 专节（逐条判定资源归属）

**判定口径**：「登录」=仅 token 有效；「成员」=登录且服务端校验调用者是该会话/群/资源属主。证据为 handler 与域层。

### 4.1 会话 / 消息类（`/api/conv/*`、`/api/history/*`、`/api/search/messages`）

| 接口 | 是否校验资源归属 | 结论与证据 |
|---|---|---|
| `GET /api/history/{conv_id}` | **是（成员）** | `history/handlers.rs:33-35` 调 `authorize_conv`，失败 403；`authorize_conv` → `Platform::may_read_conv`（`server/src/history/model.rs:11-15`）。`may_read_conv` 对直聊校验两半之一、对群校验成员（`crates/platform/src/domain/media.rs:300-340`）。**[仍存在] 无绕过证据** |
| `POST /api/conv/{conv}/send` | **是（成员）** | 发送前 `authorize_conv`（`handlers.rs` send_message 内，经 `authorize_conv`）；直聊 `to` 由 conv_id 两半派生并经 `may_read_conv`。**[仍存在]** |
| `POST /api/conv/{conv}/recall` | **是（作者）** | `recall_message` 先 `authorize_conv`，再 `store.author_of` 比对 sender，非作者拒绝（`server/src/history/handlers.rs:289` 起；hub 侧非作者静默丢弃）。**[仍存在]** |
| `POST /api/conv/{conv}/forward` | **是（源+目标双校验）** | `forward_message` 对 `from_conv_id` 与每个 `target_conv_ids` 分别 `authorize_conv`，并校验源消息 `conv_id` 一致、未撤回（`handlers.rs:330-439`，源校验约 :421）。**[仍存在]** |
| `GET /api/conv/{conv}/msg/{msg_id}` | **是（成员 + 行 conv 一致）** | `one_message` 先 `authorize_conv(path conv)`，再校验 `row.conv_id == conv_id`（`handlers.rs:447-483`），防止用 A 会话路径读 B 会话消息。**[仍存在]** |
| `GET /api/search/messages` | **是（按允许会话过滤）** | `search_messages` 用 `allowed_convs` 取调用者可见会话，索引候选再做 conv 归属复核 + 撤回过滤（`handlers.rs:486-518`；`model.rs:29-43`）。**[仍存在] 但有 500 会话扫描上限（S-19）** |
| `GET /api/conv/{conv}/unread` `/read` `/sync` | **是（成员）** | 域层 `assert_conv_participant`（`crates/platform/src/domain/read.rs:132,159,178`），非成员 403。**[仍存在]** |
| `GET /api/secret/{conv}` `/PUT` | **是（成员）** | `state` handler 显式 `require_conv_member`（`crates/platform/src/secret.rs:64`）；`configure` 委托 `set_secret_chat`，域层 `require_conv_member`（`crates/platform/src/domain/secret.rs`）。**[仍存在]** |
| `GET /api/wallet/redpacket/{id}` | **是（作者或会话成员）** | `wallet.rs:202` `if packet.from_uid != actor && !p.may_read_conv(...)` → 404（不确认存在性）。**[仍存在]** |
| `POST /api/v1/objects/{id}/access`；`GET /api/v1/objects/{id}`（签名下载） | **是（access 需登录 + 属主/引用裁决；下载为签名 capability）** | #683 后旧 `GET /api/media/{id}` `/url` 已删除，媒体统一到 wxlike-media：access 经 `verify_owned_object` / 头像 `Public` 引用裁决，下载走签名 URL 的 `verify_signed` / `resolve_share`（`crates/features/media/src/access.rs`、`src/http.rs`）；server mount 层不再有双重鉴权闸门。对象 id 经 `validate_object_id` 校验、存储 key 内容寻址，旧面的路径穿越风险（S-29）随路由删除。 |

**会话类小结**：未发现「只校验登录、不校验 conv 成员」的消息读口；`may_read_conv` 是统一闸门且被历史、密聊、钱包、媒体复用。**残留风险**：`may_read_conv` 对直聊仅校验 conv_id 两半包含 user_id，不校验两半对应用户真实存在/关系（但 conv_id 由服务端在发送时派生，攻击者难以构造他人 conv_id 且通过成员判断——属低风险，建议补用户存在性）。

### 4.2 群 / 社区 / 资料类

| 接口 | 是否校验资源归属 | 结论与证据 |
|---|---|---|
| `GET /api/groups/{id}` | **是（成员）** | `group_info` 取 `role_of`，非成员 403（`crates/platform/src/groups.rs:307-336`）。**[仍存在]** |
| `GET /api/groups/{id}/members` | **是（成员）** | `list_members` 先 `is_member`（`groups.rs:343-363`）。**[仍存在]** |
| `POST /api/groups/{id}/members` | **是（管理员）** | `add_members` → 域 `assert_manager`（`groups.rs:107-166`；`domain/groups.rs`）。**[仍存在]** |
| `DELETE /api/groups/{id}/members/{uid}` | **是（群主）** | `remove_member` → `assert_owner`（`groups.rs:168-197`；`domain/groups.rs:274`）。管理员不可踢（S-12）。**[仍存在]** |
| `PUT /api/groups/{id}/remark-mine` | **是（成员，SQL 带 user_id）** | `set_my_remark` 调 `repo_set_my_remark`，UPDATE `WHERE group_id=? AND user_id=?`，0 行 `ensure_updated` 报错（`domain/groups.rs:317-324`；repo SQL `domain/repo/groups.rs`）。**[仍存在]** |
| `PUT /api/groups/{id}/visibility` `/dissolve` | **是（管理员/群主）** | 委托 `set_group_visibility`/`dissolve_group`，域层鉴权（`groups.rs:250-303`）。**[仍存在] 域层未逐行读 [未验证]** |
| 公告/禁言/审批/邀请/审批入群 | **是（写=管理员；读=成员）** | `groups_admin.rs:50-87`（公告读显式 `is_member`）、`:130-166`（全员禁言读成员）、`:178-202`（写委托域层）、`:216-257`（入群审批委托 `decide_join_request`）。**[仍存在]** |
| `POST /api/groups/{id}/mention-all` | **待核实** | handler 仅 `Authed` 后委托 `platform.mention_all`（`groups_admin.rs:264-274`），域层是否 `assert_member` 未逐行验证（S-11）。 |
| `GET /api/profile/{user_id}` | **否（匿名）** | 无 `Authed`（`users.rs:29` 路由；`users.rs:285-298`）。**[仍存在] S-01** |
| `PUT /api/profile` | **是（actor 取自 token）** | `update_profile` 用 `authed.user_id`，不信任 body user_id（`users.rs` update handler）。**[仍存在]** |
| `GET /api/friends` `/requests` | **是（按 token user 过滤）** | 列表查询均以 `authed.user_id` 为 owner（`friends.rs:19-27`）。**[仍存在]** |
| `PUT /api/friends/{user_id}/remark` `DELETE /api/friends/{user_id}` | **是（好友关系）** | 域层按 `(actor,user_id)` 操作（`friends.rs:26-27`；`relations.rs:32` PATCH）。**[仍存在] 好友关系校验未逐行读 SQL [未验证]** |
| 社区/频道/主题消息与角色 | **部分** | `communities.rs:17-44`、`perms.rs:20-24` 均 `Authed` 并委托域层；成员/角色校验在域层，本审计未逐行展开 [未验证]。建议补 IDOR 测试。 |
| `GET /api/audit/self` | **是（仅本人）** | `audit_self` 用 `authed.user_id` 查 `audit_of(actor,100)`（`lib.rs:249-254,501`）。**[仍存在]** |
| 管理员面 `/api/admin/*` | **是（AdminAuth）** | `AdminAuth` 校验 `x-admin-token`（`auth.rs:171-190`）；`identity_admin.rs`、`report.rs`、`trust.rs`、`reconcile.rs` 路由均挂管理员提取器。**[仍存在]** |

### 4.3 资料类（用户资料 / 备注 / 共同群）

- `GET /api/profile/{user_id}`：**匿名可访问**，仅返回 `user_id/name/avatar`（`users.rs:285-298`）。桌面矩阵 §一.4 第 48 行已注「signature 恒空」。结论：**低危信息枚举（S-01）**，非越权读私密资料（私密字段未返回）。
- 联系人备注 `relations.note.set` 写的是好友备注（`PUT /api/friends/{user_id}/remark`，`friends.rs:26`），**不是**改自己资料；`PUT /api/profile` 才是自己资料，且 actor 取自 token。**[仍存在] 无 body 信任 user_id 问题**。
- 「共同群」`relations.common_groups`：服务端**无专用路由**（全仓未见 `/api/friends/{id}/common-groups`），桌面桥可能基于本地群成员投影计算（矩阵 §一.4 第 48 行标真实，证据为桥 `dispatch.inc:284`）。属「桥本地计算」，非服务端 IDOR，但多端不一致（见 §6）。

### 4.4 越权结论

- **未发现可直接利用的 P0/P1 IDOR**：消息/会话/群/密聊/钱包/媒体主链路统一走 `may_read_conv` 或域层成员/作者/管理员校验，且多处用「404 而非 403」避免存在性泄漏（如红包 `wallet.rs:202-204`）。
- **确认的越权/弱鉴权点**：S-01（匿名 profile 枚举，P2）；S-11（mention-all 域层待核实，P2）；社区/频道域层归属未逐行验证（建议补测）。
- **共性弱点**：大量写口的归属校验下沉到 domain 层，handler 层只看到 `Authed`；这种结构依赖每个 domain 方法自觉校验，**缺少统一的资源归属中间件/契约测试**，新增路由易漏（S-30 测试缺口）。

---

## 5. 幂等与 seq 一致性专节

### 5.1 发送幂等：维度、存储、并发、重放体

- **维度**：`(user_id, conv_id, idempotency_key)`，经 `SHA256(key || user || conv)` 截断 16 字节派生 `msg_id`（`server/src/history/model.rs:156-166`）。key 为空时不派生确定性 id（走 hub 随机 id）。
- **存储**：幂等不单独建表，而是落到 `messages.msg_id` 列 + 部分唯一索引 `WHERE msg_id IS NOT NULL`（`crates/core/src/store.rs:147-149`）。即「幂等记录 = 消息行本身」，**无 TTL、无独立请求 hash 表**（对比钱包有 `wallet_idem` 表与 24h GC，`domain/wallet.rs:234-248`）。
- **并发双请求**：两请求同 key 同时到达，HTTP 层 `http_send_replay` 预查 `store.message_by_id` 可能都为 None（`handlers.rs:257-276`），随后都进 `hub.submit`；归档 `store.append` 靠 `msg_id` 唯一索引，输家 `Ok(None)`（`core/src/store.rs:164-213`），再由 `check_replay` 比对信封：同参返回 `Ok(())`（`crates/net/src/mq_hub/guards.rs:70-78`），异参抛 `QuoteReplayConflict` → HTTP 409（`handlers.rs:130-131,274-275`）。**结论：并发同参不会双写，异参返回 409，机制成立。**
- **重放返回体一致性**：
  - HTTP 发送响应 `send_ok` 首次与重放**形状相同**（都只含 `msg_id/conv_id/accepted`，`handlers.rs:165-171`），因此 HTTP 层重放稳定。
  - 但**响应不含 seq/sent_at/body**，客户端无法从重放响应拿到权威序号；历史回显时 seq 来自信箱（见 5.2）。**[仍存在] S-02**。
  - 转发幂等同口径：`forward` 用 `idempotent_msg_id(key,user,to_conv)`（`handlers.rs:439`），并发输掉一方回 409、重试回读原 msg_id（`handlers.rs:352` 注释）。

### 5.2 seq 分配机制（两套编号）

1. **信箱 seq（会话内单调，推荐权威）**：`message` crate 用 `owner_seq` 表 `UPSERT ... RETURNING seq` 在事务内分配（`crates/message/src/store/tx.rs`），重复 `msg_id` 插入时回滚本次 seq 自增（`crates/message/src/store/mailbox.rs:80-94`）。`fetch_before` 按会话内 seq 倒序分页。
2. **归档 seq（全局 rowid）**：`messages.seq INTEGER PRIMARY KEY AUTOINCREMENT`（`crates/core/src/store.rs:80`），`append` 返回 `last_insert_rowid()`（`core/src/store.rs:164-213`），全局单调但**不按 conv 分组、有洞**（回滚/失败也消耗 rowid）。
3. **历史接口选号逻辑**：`GET /api/history/{conv_id}` 优先 `mailbox.fetch_before`，信箱非空时用 `history_archive::read_page` 按信箱 seq 取正文（`handlers.rs:44-57`）；**信箱为空（老数据/镜像失败）时退回归档 `store.page_messages` 并用 `message_json(row)` 输出全局 `row.seq`**（`handlers.rs:59-75`）。单条消息 `GET /api/conv/{conv}/msg/{msg_id}` 也在缺信箱 seq 时回退 `row.seq`（`handlers.rs:482-483`）。
4. **重放 seq 历史问题核实（区分已修复/仍存在）**：
   - **[已修复] 发送响应硬编码 seq=0**：历史提示称「重放返回 seq 曾硬编码 0，0.4.2 靠客户端 DB 判重 + `next_seq()` 兜底」。当前服务端发送响应 `send_ok` 仅 `{msg_id,conv_id,accepted}`，**已不含 seq 字段，不存在硬编码 0 的发送响应**（`server/src/history/handlers.rs:165-171`）；重放与首次返回同一 `msg_id`、同一响应形状（`handlers.rs:264-282`）。
   - **[仍存在] 空信箱回退把全局 rowid 当会话 seq**：信箱为空（老数据/镜像失败）时历史回退 `store.page_messages` 并用 `message_json(row)` 输出全局 `row.seq`（`server/src/history/handlers.rs:59-75`、`handlers.rs:482-483`；`crates/core/src/store.rs:80`）。客户端若以该 seq 作 `before_seq` 游标，信箱补齐后可能错位。见 **S-07**。客户端 DB 判重是在下游补上游的错，服务端应统一以信箱 `owner_seq` 为权威游标。

### 5.3 跨表写入事务性

| 写操作 | 事务边界 | 问题 | 证据 |
|---|---|---|---|
| 消息归档（conversations upsert + messages insert） | **无显式事务**（同一连接两次 execute，autocommit） | 消息失败但会话 `updated_at_ms` 已更新；无 last_message/未读同事务 | `crates/core/src/store.rs:164-213`（S-08/S-10） |
| 归档 → 信箱镜像 | **跨库/跨连接，非事务**；镜像失败仅 `eprintln!` | 归档成功、信箱缺失 → 历史回退全局 seq | `crates/net/src/mq_hub/delivery.rs:214-225`（S-03） |
| 信箱 seq 分配 + 消息插入 | **同事务**，重复 msg_id 回滚 seq | 机制正确 | `crates/message/src/store/tx.rs`；`mailbox.rs:80-94` |
| 钱包转账/红包扣款 + 流水 + 红包行 | **同 `with_tx`** | 业务事务正确；但幂等行事后写（S-05） | `crates/platform/src/domain/wallet.rs:267-279` |
| 群创建（group + owner member + 成员行） | 同一连接顺序 insert，**未见显式事务包裹**（`create_group` 内 `insert_group/insert_member` 多次 execute 后 `drop(c)`） | 中途失败留半成品群/成员；随后 `sync_mailbox_members` 失败仅 eprintln | `crates/platform/src/domain/groups.rs:141-156`（S-31，见 §3 补充） |
| 平台迁移（多步 DDL + schema_migrations） | **每步同事务**，失败整链回滚 | 正确 | `crates/platform/src/storage/migrate.rs:113-116` |
| G05 删帖 → 撤收藏 | 透传同一 SQLite 连接到 content 事务 | 同事务，正确（晚绑定破环） | `server/src/content_mount.rs:183-195` |
| 群成员变更 → 信箱成员快照 | 全量重置，失败仅 eprintln，不回滚群成员变更 | 信箱成员快照可能滞后，下次变更再重置 | `crates/platform/src/domain/groups.rs:96-115` |

### 5.4 幂等机制横向对比

| 域 | 键维度 | 存储 | TTL | 并发保护 | 重放体 | 主要缺口 |
|---|---|---|---|---|---|---|
| 消息发送 | `(user,conv,key)`→msg_id | `messages.msg_id` 唯一索引 | 无（随消息永久） | 唯一索引 + hub replay 比对 | 仅 `{msg_id,...}`，无 seq | 响应不完整（S-02）、归档/信箱非事务（S-03） |
| 建群 | 裸 `key`（**无 user**） | `idempotency` 表 PK | 无 | 无唯一业务约束（仅 PK） | 存首次 response JSON | 跨用户碰撞（S-04/S-17） |
| 加群成员 | `group.add_members:{gid}:{user}:{key}` | `idempotency` 表 | 无 | 同上 | 存 `{added}` | 重放先于鉴权（见 §4 注） |
| 钱包转账/红包 | `(user_id,key)` | `wallet_idem` 表 | 24h GC | **事后写，无事务内占位** | 存首次 response | 崩溃/并发双写（S-05/S-06） |
| G05 动作面 | 透传 action params | 各 feature crate | 各异 | 动作自管 | 域 JSON | 未统一幂等契约 |

---

## 6. 与桌面 action 对齐表（`docs/win-action-matrix.md` 82 项逐条核对）

### 6.1 计数方法与抽样验证

- 用脚本解析 `docs/win-action-matrix.md` §一表格数据行：**82 行**，状态单元格 **真实 70 / 演示 1 / 未实现 11**，与文档 `docs/win-action-matrix.md:24` 声明的 `82=70/1/11` **完全一致**（解析时兼容幂等键模板内未转义 `|` 导致的列错位，如 `identity.qr_login.cancel` 行）。
- B 表（`docs/win-real-demo-inventory.md` §1，50 页面）：本次未用脚本复算 41/4/5（其表格为「域×页面×真实/演示/未实现」宽表，状态词在单元格内而非独立列），**[未逐行验证]**；仅核对了 §0 复跑命令存在（`docs/win-real-demo-inventory.md:31-45`）。
- 服务端判定基于本审计 §2 路由清单 + `ui/src-tauri/src/core_bridge/dispatch.inc`、`messaging.inc`、`domains/content.inc`、`support_state.inc`。

### 6.2 三类计数（服务端能力视角）

> 分类定义（对应任务要求的三类）：
> - **服务端有（契约对齐）= A**：路由存在、桥有转发、鉴权与语义基本一致。
> - **契约不符 = B**：服务端有路由但桌面依赖本地投影 / 字段或路径不一致 / 双轨 / 仅只读或 501 占位（含「桥标真实但服务端无权威契约」）。
> - **服务端没有 = C**：无路由，或诚实 501/STUBBED/无发布源。
> - 另列 **L 纯桌面本地动作**（锁屏、选中、字母索引、窗口、构建常量、本地自启/通知/存储/服务器地址等，设计上无需服务端）与 **N/A 演示行**，不计入服务端三类。

| 三类 | 计数 | 代表项 |
|---|---|---|
| **A 服务端有且对齐** | **45** | 登录/扫码/登出、消息历史/发送/撤回/转发/已读、好友/请求/拉黑、群核心（资料/成员/公告/备注/加人/审批/禁言）、朋友圈、收藏、通知、搜索、媒体上传/下载、小程序卸载、偏好等 |
| **B 有但契约不符/本地投影/占位** | **15** | 会话列表(#11/13/15)、pin/mute(#16/17)、草稿(#19-21)、read_all(#18)、ensure(#22/49)、profile/共同群(#48)、mini.list(#77)、discover 动作(#66)、通话双轨(#50)、公众号矩阵过时(#80)、unlock(#8) |
| **C 服务端没有** | **9** | 群改名(#40)、群二维码(#47)、app.update(#64)、mini.install(#78)、表情/语音面板(#31)、全局快捷键(#55)、存储位置(#60)、短视频/游戏入口(#82 部分)、通话媒体平面(#50) |
| L 纯本地设计（不计入三类） | 12 | lock、select、字母索引、路由跳转、版本常量、自启、系统通知、存储状态/清缓存、服务器地址配置等 |
| N/A 演示行 | 1 | #10 手机端参考稿 |

> 合计 45+15+9+12+1 = 82；**服务端相关三类合计 69 项（A45/B15/C9）**，其余 13 项为纯本地/演示。边界项（unlock、ensure、mini.list、#82）在 6.3 行内给出判定理由；#46 群成员移除为「桌面未实现但服务端有」，计入 A（服务端能力存在）。

### 6.3 82 项逐条核对表

| # | action（简） | 桌面状态 | 服务端判定 | 证据 / 说明 |
|---|---|---|---|---|
| 1 | identity.session.restore | 真实 | A | `GET /api/me`（`users.rs:27`）+ `GET /api/sessions`（`sessions.rs:18`） |
| 2 | identity.session.projection | 真实 | A | `GET /api/me`（`users.rs:27`） |
| 3 | identity.session.login | 真实 | A（双轨注意） | `POST /api/login`（`users.rs:23`）；另有 `/api/login/challenge`（`identity_mount.rs:88`），见 S-23 |
| 4 | identity.qr_login.create | 真实 | A | `POST /api/qr/tickets`（`qr_login.rs:33`）；identity 轨 `/api/qr/login`（`identity_mount.rs:97`） |
| 5 | identity.qr_login.poll | 真实 | A | `GET /api/qr/tickets/{id}`（`qr_login.rs:34`）；`/api/qr/login/{id}`（`identity_mount.rs:106`） |
| 6 | identity.qr_login.cancel | 真实 | A | `POST .../reject`（`qr_login.rs:37`；`identity_mount.rs:102`） |
| 7 | security.lock | 真实 | L | 纯客户端锁屏，无服务端端点（设计） |
| 8 | security.unlock | 真实 | B/L | 无独立 unlock 端点；复用登录/`/api/me` 校验，桌面本地解锁态，契约需明确 |
| 9 | identity.session.logout | 真实 | A | `POST /api/logout`（`users.rs:30`）+ `POST /api/sessions/{sid}/revoke`（`sessions.rs:21`） |
| 10 | 手机端确认三态 | 演示 | N/A | 桌面演示稿，无 action（矩阵已标演示） |
| 11 | messaging.conversations.list | 真实 | **B** | **服务端无 `GET /api/conversations`**；桥读本地 SQLite `s.conversations()`（`messaging.inc:426`），见 S-26 |
| 12 | conversation.select | 真实 | L | 本地 UI 选中态 |
| 13 | conversations.list(filter) | 真实 | **B** | filter 在桥本地 `retain`（`messaging.inc:431-438`），服务端无列表过滤契约 |
| 14 | 新建聊天 go("/contacts") | 真实 | L | 本地路由跳转 |
| 15 | conversations.list(query) | 真实 | **B** | query 在桥本地过滤（`messaging.inc:437-438`），服务端无会话搜索列表 |
| 16 | messaging.conversation.pin | 真实 | **B** | 桥仅写本地 KV（`messaging.inc:22-33`）；服务端无 per-conv pin（仅群 mute-all `groups_admin.rs:23`），S-26 |
| 17 | messaging.conversation.mute | 真实 | **B** | 同 pin，本地 KV；服务端无 per-conv mute（`read.rs` 仅 unread/read/sync） |
| 18 | messaging.conversation.read_all | 真实 | **B** | 服务端仅有单会话 `POST /api/conv/{conv}/read`（`read.rs:19`），无 read-all 批量端点；桥实现未逐行核实 [未验证] |
| 19 | messaging.draft.get | 真实 | **C/B** | 无会话草稿路由；仅有朋友圈草稿 `/api/moments/drafts`（`moments.rs:24`）；桥本地 KV，S-26 |
| 20 | messaging.draft.save | 真实 | **C/B** | 同上 |
| 21 | messaging.draft.clear | 真实 | **C/B** | 同上（桥 `kv_delete draft:{conv}`） |
| 22 | messaging.conversation.ensure | 真实 | **B** | 无独立 ensure 路由；直聊会话在首次 send 时由 core `append` upsert 隐式创建（`core/src/store.rs:164-170`），契约不显式 |
| 23 | messaging.messages.page | 真实 | A | `GET /api/history/{conv_id}`（`history/mod.rs:72`）；注意路径非 `/api/conv/{id}/messages`，游标 `before_seq/next_before_seq` |
| 24 | messaging.send | 真实 | A（响应缺口） | `POST /api/conv/{conv}/send`（`history/mod.rs:73`）；幂等见 §5，响应无 seq（S-02） |
| 25 | messaging.send retry / messaging.retry | 真实 | A | 复用 send；桥 outbox 重发（`dispatch.inc:217`） |
| 26 | messaging.recall | 真实 | A | `POST /api/conv/{conv}/recall`（`history/mod.rs:74`），作者校验 |
| 27 | messaging.forward | 真实 | A | `POST /api/conv/{conv}/forward`（`history/mod.rs:75`），双会话校验 |
| 28 | messaging.read | 真实 | A | `POST /api/conv/{conv}/read`（`read.rs:19`） |
| 29 | media.upload.begin/part/complete + send | 真实 | A（双轨） | feature 媒体 `/api/v1/uploads*`（`feat/media/src/http.rs:98-101`）+ server 适配 `/api/v1/uploads/{id}/parts`（`media_mount.rs:133-134`），两套分片路径需统一 |
| 30 | media.blob.get | 真实 | A | 先 `POST /api/v1/objects/{id}/access` 取短期签名 URL，再 `GET /api/v1/objects/{id}` 下载字节（`crates/features/media/src/http.rs`）；#683 后旧 platform `GET /api/media/{id}`（已删的 `crates/platform/src/media.rs`）不再存在 |
| 31 | 表情/截图/语音面板 | 未实现 | C/L | 桌面显式 toast；服务端有 sticker 路由（`stickers.rs:19-27`）但无语音消息专用面 |
| 32 | relations.list | 真实 | A | `GET /api/friends`（`friends.rs:24`） |
| 33 | 字母索引 | 真实 | L | 本地 DOM 滚动 |
| 34 | relations.star.set | 真实 | A（待核实字段） | `PATCH /api/friends/{user_id}`（`relations.rs:32`）/ `PUT /api/friends/{uid}/remark`（`friends.rs:26`）；star 字段落库未逐行验证 |
| 35 | relations.requests.incoming | 真实 | A | `GET /api/friends/requests/incoming`（`friends.rs:22`） |
| 36 | relations.request.send | 真实 | A | `POST /api/friends/requests`（`friends.rs:19`） |
| 37 | relations.request.accept | 真实 | A | `POST .../accept`（`friends.rs:20`） |
| 38 | relations.request.decline | 真实 | A | `POST .../decline`（`friends.rs:21`） |
| 39 | relations.block | 真实 | A | `PUT/DELETE /api/blocks/{uid}`（`relations.rs:20-21`） |
| 40 | 群聊改名（name） | 未实现 | **C** | 无 `PUT /api/groups/{id}`（`groups.rs:19-32`）→405；S-14 |
| 41 | group.settings.set（approval/all_muted） | 真实 | A | `PUT /api/groups/{id}/approval`（`groups_admin.rs:25`）、`PUT /mute-all`（`:23`）；approval 无 GET（S-13） |
| 42 | group.settings.get | 真实 | B | 有 `GET /api/groups/{id}`（`groups.rs:21`）+公告+禁言；**缺 approval 读**（S-13） |
| 43 | group.announcement.get/set | 真实 | A | `GET/PUT /api/groups/{id}/announcement`（`groups_admin.rs:19-20`） |
| 44 | group.remark.set | 真实 | A | `PUT /api/groups/{id}/remark-mine`（`groups.rs:30`） |
| 45 | group.member.add | 真实 | A | `POST /api/groups/{id}/members`（`groups.rs:22`） |
| 46 | group.member.remove | 未实现(桌面无入口) | **A（服务端有）** | `DELETE /api/groups/{id}/members/{uid}`（`groups.rs:26`）；桌面 UI 无调用，属桌面缺口而非服务端缺失 |
| 47 | group.qr.get | 未实现 | **C** | 无二维码载荷；仅有邀请 token（`groups_admin.rs:26`）；S-27 |
| 48 | relations.profile/note/common_groups | 真实 | **B** | `GET /api/profile/{uid}` 匿名且仅 name/avatar（`users.rs:29,285-298`，S-01）；备注 `PUT /api/friends/{uid}/remark`；**common_groups 无专用路由**（桥本地算） |
| 49 | conversation.ensure（通讯录发消息） | 真实 | B | 同 #22 |
| 50 | call.*/video.* | 未实现 | **C/B** | G09 `/api/calls/*` 全 501（`calls_mount.rs:35-50,69`）；旧 `/api/call/{conv}/*` 并存（`call.rs:20-33`），S-15 |
| 51 | preferences.get | 真实 | A | `GET /api/preferences`（`account.rs:23`） |
| 52 | preferences.set | 真实 | A | `PUT /api/preferences`（`account.rs:23`） |
| 53 | preferences.set（通知） | 真实 | A | 同上 + `/api/notification-rules`（`notification.rs:17-25`） |
| 54 | preferences.set（主题） | 真实 | A | `PUT /api/preferences`（`account.rs:23`） |
| 55 | platform.shortcut.register | 未实现 | L/C | 桌面全局快捷键，无服务端（设计） |
| 56 | preferences.set（其他） | 真实 | A | `PUT /api/preferences` |
| 57 | platform.notification.show | 真实 | L | 本地系统通知 |
| 58 | storage.status | 真实 | L | 本地存储状态；服务端媒体备份 `/api/v1/backups`（`feat/media/src/http.rs:115-121`）语义不同 |
| 59 | storage.cache.clear | 真实 | L | 桌面 0.4.2 真删本地 cache/，无服务端 |
| 60 | storage.location（只读） | 未实现 | L | 本地路径配置，无迁移写口 |
| 61 | platform.autostart.get/set | 真实 | L | 桌面自启，无服务端 |
| 62 | preferences.set（账号） | 真实 | A | `PUT /api/preferences`；账号资料 `PUT /api/profile`（`users.rs:28`） |
| 63 | import.meta.env.VITE_APP_VERSION | 真实 | L | 构建常量（矩阵注 Cargo.toml 版本不同源，`docs/win-real-demo-inventory.md:11`） |
| 64 | app.update.check | 未实现 | **C** | 无发布源；`support_state.inc:1183-1185` STUBBED；S-28 |
| 65 | app.server.config.get/set | 真实 | L | 桥本地持久化 base_url（`server.inc:11-60`），服务端无对应配置端点 |
| 66 | discover.services | 真实 | **B** | 只读目录 `GET /api/services`（`service-catalog/src/http.rs:60`）；动作面 `/api/v1/{utilities,reservations,retail,games,services}/actions` 全 501（`providers_mount.rs:42-47,68`） |
| 67 | moment.feed | 真实 | A | `GET /api/moments/feed`（`moments.rs:22`） |
| 68 | moment.publish | 真实 | A | `POST /api/moments`（`moments.rs:21`） |
| 69 | moment.like/unlike | 真实 | A | `POST/DELETE /api/moments/{id}/likes`（`moments.rs:29-30`） |
| 70 | moment.comment | 真实 | A | `POST /api/moments/{id}/comments`（`moments.rs:31`） |
| 71 | moment.feed（通知中心） | 真实 | A | `GET /api/notifications`（`inbox.rs:17`）+ 朋友圈通知 |
| 72 | notification.list/read | 真实 | A | `GET /api/notifications`、`POST /api/notifications/read`（`inbox.rs:17-18`） |
| 73 | favorite.list | 真实 | A | `GET /api/favorites`（`favorites.rs:21`）+ `/api/v1/favorites/actions`（`favorites_mount.rs:84`） |
| 74 | favorite.add | 真实 | A | `POST /api/favorites`（`favorites.rs:20`） |
| 75 | favorite.remove | 真实 | A | `DELETE /api/favorites/{id}`（`favorites.rs:27`） |
| 76 | favorite.one/update | 真实 | A | `GET/PUT /api/favorites/{id}`（`favorites.rs:25-26`） |
| 77 | mini.list | 真实 | **B** | `GET /api/miniapps` 读本地 `mini-state.json`（`mini_mount.rs:345,365-373`），非服务端权威目录，S-24 |
| 78 | mini.install | 未实现 | **C** | `POST /api/mini-installs` 501（`mini_mount.rs:324-330`）；另有 `/api/mini/install`（`mini_runtime.rs:523`）需根信任，S-28 |
| 79 | mini.uninstall | 真实 | A（语义弱） | `DELETE /api/mini-installs/{app_id}`（`mini_mount.rs:354`）；恒返 `{}`（S-24） |
| 80 | 公众号/文章 | 未实现(矩阵) | **B（矩阵过时）** | 服务端**有** `GET/POST/PUT/DELETE /api/publishers*`、`/api/articles*`（`articles.rs:20-31`）+ `/api/v1/content/actions/official.*`（`feat/content/src/http.rs:93-136`，挂载 `content_mount.rs:115`）；桥 g05 转发（`domains/content.inc:68-86,109-120`）；**桌面 win UI 无入口**。S-25 |
| 81 | search.query | 真实 | A | `GET /api/search/content`（`content_index.rs:20`）+ `POST /api/v1/search/actions`（`search_mount.rs:45`）+ `GET /api/search/messages`（`history/mod.rs:77`） |
| 82 | 短视频/游戏/视频号入口 | 未实现 | **B/C** | 视频流 `GET /api/videos/feed`（`video_feed.rs:22`）、`/api/video/*`（`video/src/http/mod.rs:40-66`）；游戏/生活服务动作 501（`providers_mount.rs:42-47`）；桌面 discover 仅只读目录 |

### 6.4 「桌面标 IMPLEMENTED（真实）但服务端没有 / 仅本地」清单（重点）

| 桌面 action | 桌面证据 | 服务端事实 | 性质 |
|---|---|---|---|
| `messaging.conversations.list`（#11/#13/#15） | `messaging.inc:406-430` 读本地 `s.conversations()` | 无 `GET /api/conversations`；filter/query 在桥本地 | **本地投影冒充服务端列表**，多端不同步（S-26） |
| `messaging.conversation.pin`（#16） | `messaging.inc:22-33` 仅 `kv_get/kv_put` | 无 per-conv pin 路由 | 本地 KV，无服务端权威态 |
| `messaging.conversation.mute`（#17） | 同上 | 无 per-conv mute（仅群/通话 mute） | 本地 KV |
| `messaging.draft.get/save/clear`（#19-21） | 桥 `draft:{conv_id}` KV（矩阵证据 `messaging.inc:337-345`） | 无会话草稿路由（仅朋友圈草稿 `moments.rs:24`） | 本地草稿，多端不同步 |
| `messaging.conversation.read_all`（#18） | `dispatch.inc:223` 臂 | 仅单会话 read（`read.rs:19`），无批量 | 契约缺口（桥是否循环未逐行核实） |
| `messaging.conversation.ensure`（#22/#49） | `dispatch.inc:226` | 无显式 ensure；会话在 send 时隐式 upsert | 契约不显式，依赖发送副作用 |
| `relations.profile` 共同群（#48） | `dispatch.inc:283-284` | 无 common-groups 专用路由；profile 匿名且字段稀疏 | 桥本地计算/字段不全 |
| `mini.list`（#77） | `discover-api.ts:57-65` | `GET /api/miniapps` 读服务端本地 JSON 文件，非多用户权威目录 | 服务端有路由但数据源是单机文件（S-24） |
| `discover.services`（#66） | `menu.tsx:44-148` | 只读目录有，动作面全 501 | 「真实」仅限只读，写动作不可用 |
| `app.server.config.*`（#65） | `server.inc:11-60` | 纯桥本地配置，服务端无端点 | 设计为客户端配置，非缺口但需在契约注明 |
| `storage.status/cache.clear`（#58/#59） | 桌面本地 | 无对应服务端存储状态（媒体备份语义不同） | 本地设计 |

> 反向清单（**桌面标未实现但服务端其实有**）：#46 群成员移除（服务端 `DELETE /api/groups/{id}/members/{uid}` 存在，仅桌面无 UI 入口）；#80 公众号/文章（服务端 REST + action 面均存在，矩阵搜索范围漏 `crates/**`，S-25）。

---

## 7. 占位式实现清单（501 / 空数组 / 恒成功 / 本地文件冒充）

| 类型 | 位置 | 行为 | 判定 |
|---|---|---|---|
| 诚实 501 | `server/src/calls_mount.rs:35-50,55-85,91-117` | 14 个通话/录制/直播路由先鉴权+校验 JSON，再返 `501 CALL_*_NOT_CONFIGURED`，不伪造接通 | 诚实占位（补丁债=媒体平面） |
| 诚实 501 | `server/src/providers_mount.rs:42-47,51-77` | 5 个 `/api/v1/{utilities,reservations,retail,games,services}/actions/{action}` 无凭据→`501 PROVIDER_NOT_CONFIGURED` | 诚实占位 |
| 诚实 501 | `server/src/mini_mount.rs:324-330` | `POST /api/mini-installs` 返 501（缺二进制流式核心） | 诚实占位（提示已知缺失） |
| 诚实 501 | `server/src/mini_mount.rs:334-340` | 包体下载 501 | 诚实占位 |
| 诚实 501 | `server/src/identity_mount.rs:461` | 短信供应商缺失→`501 SMS_CHANNEL_NOT_CONFIGURED`，不回显验证码 | fail-closed，正确 |
| 已装配（原诚实 501） | `server/src/identity_mount/sms.rs::keys_rotate` | #684 3B-2a 起 PG 原生 async（事务内 `FOR UPDATE`+epoch CAS，写 `security_rotation` 审计）/SQLite 同步域函数；400/404/409/500 分类，不回显内部细节 | 不再 501 |
| 原生 async PG 端口 | `crates/features/identity/src/pg_identity.rs`（`IdentityStorePort` + `PgIdentityStore`） | #684 3B-5：devices / prekey_bundles / captcha / recovery_codes 四张表的读写迁入原生 async sqlx 共享 `PgPool`，`#[async_trait]` 端口由 server 组合根经共享平台 PG 池注入 `IdentityState.store`；认领在事务内 `SELECT ... FOR UPDATE` 回写 OTK，并发只领一次。SQLite 仅保留测试边界，不构成生产第二实现；PG 测试经 `WXLIKE_TEST_PG_URL` env-gated（`server/tests/postgres_identity_pg_store.rs`） | 后续：devices/keys/recovery HTTP handler 的编排（会话聚合、关系闸门、TOTP、argon2、审计）仍经既有平台门面 offload，待随编排端口继续收敛 |
| 诚实 501 | `server/src/routes/dev.rs:54-62` | TURN 未配 secret→鉴权后 501 | 正确 |
| 诚实 503 | `server/src/ai_mount.rs:185` | 无供应商→`503 DEPENDENCY_UNAVAILABLE`，不返回样例 | 正确 |
| 诚实 503 | `server/src/identity_mount.rs:519-569` | 限流存储不可用→`503 RATE_LIMIT_UNAVAILABLE`，不退化内存表 | fail-closed，正确 |
| 恒成功空响应 | `server/src/mini_mount.rs:301-319` | `DELETE /api/mini-installs/{app_id}` 无论是否存在都 `Ok(Json({}))`，并撤权 | **假成功语义**（S-24），应返 `{removed}`/404 |
| 本地文件充当服务端目录 | `server/src/mini_mount.rs:345,365-373` | `GET /api/miniapps` 读 `mini-state.json` 的 `MiniService` HashMap；安装/授权态按进程内 user map | 单机文件，非多用户权威存储（S-24） |
| 空数组/降级内存 | `server/src/content_mount.rs:73-108` | g05.db 打开失败/目录不可创建时降级 `Content::in_memory()`，启动日志 warn「仅演示/只读」 | 显式降级但**进程重启数据丢失**，需在响应/健康检查体现 |
| 桥侧 STUBBED 登记 | `ui/src-tauri/src/core_bridge/support_state.inc:1179-1186` | `wallet.redpacket.list`、`relations.group.qr.get`、`app.update.check` 登记 STUBBED，处理器返 NotImpl | 诚实登记（注意 `wallet.redpacket.list` 服务端确无列表路由，与注释一致） |
| 桥侧目录登记但消费侧阻塞 | `ui/src-tauri/src/core_bridge/support_state.inc:1072-1084` | `official.publisher.*`/`official.article.*` 登记在 `IMPLEMENTED_ACTIONS`，但 `dispatch.inc:394` 注释称「消费侧显式阻塞」；实际 `g05_action_call` 转发到 `/api/v1/content/actions/official.*`（`domains/content.inc:68-86`），服务端已实现（§6 #80） | **登记与代码/服务端不一致**，需清理（S-25） |
| 旧注释/双轨 | `crates/platform/src/call.rs:20-33` vs `server/src/calls_mount.rs:35-50` | 旧 `/api/call/{conv}/*` 信令面真实挂载，G09 面 501，二者语义重叠 | 契约混乱（S-15） |
| 无 `app.update` 发布源 | 全仓无 `/api/app/update` 或发布清单路由 | 桌面 `app.update.check` STUBBED（`support_state.inc:1185`） | 能力缺失（S-28） |

> 说明：本审计未发现「路由存在但 handler 恒返回 `[]`/`{}` 且无任何注释说明」的恶意假实现；主要问题是**恒成功删除**（mini uninstall）、**本地文件冒充服务端权威态**（mini list）、以及**桥目录登记与服务端实际能力漂移**（official）。

---

## 8. 本域目标架构提案

> 原则：**单一权威契约 + 显式版本化 + 资源归属统一中间件 + 幂等/一致性内建 + 可观测/可测试左移**。以下为提案，不代表现状；目录与类型为草案。

### 8.1 分层架构

```mermaid
flowchart TD
    subgraph L1[接入层 adapter]
        HTTP[axum HTTP Router<br/>版本前缀 /api/v1]
        WS[WebSocket /ws]
        QUIC[QUIC/Hub 信封]
    end
    subgraph L2[应用层 application]
        CMD[Command handlers<br/>幂等/事务/鉴权编排]
        QRY[Query handlers<br/>分页/可见性过滤]
        MW[中间件: request-id/authz/rate-limit/audit/error]
    end
    subgraph L3[领域层 domain]
        CONV[Conversation/Message 聚合]
        GROUP[Group/Member/Role]
        IDENT[Identity/Session/Device]
        WALLET[Wallet/Redpacket]
        CONTENT[Content/Favorite/Search]
        MEDIA[Media/Object]
    end
    subgraph L4[基础设施 infra]
        DB[(SQLite/Postgres 仓储)]
        CACHE[Redis/内存缓存 + 失效广播]
        OBJ[对象存储 S3/本地盘]
        MQ[Outbox/事件总线]
        OBS[Metrics/Trace/审计]
    end
    HTTP --> MW --> CMD & QRY
    WS --> CMD
    QUIC --> CMD
    CMD --> CONV & GROUP & IDENT & WALLET & CONTENT & MEDIA
    QRY --> CONV & GROUP & CONTENT
    CONV & GROUP & IDENT & WALLET & CONTENT & MEDIA --> DB
    CONV --> CACHE & MQ
    MEDIA --> OBJ
    CMD --> OBS
    QRY --> OBS
```

- **接入层**只做协议适配（HTTP/WS/QUIC）、DTO 反序列化、状态码映射；不写业务 SQL。
- **应用层**负责用例编排：鉴权上下文、幂等占位、事务边界、outbox、审计；handler 不直接持有 `rusqlite::Connection`（现状 `offload` 阻塞线程池是过渡形态，应收敛为仓储 trait）。
- **领域层**纯业务规则（成员判定、seq 分配、红包扣款、可见性），不依赖 axum/rusqlite 具体类型。
- **基础设施层**实现仓储/缓存/对象存储/消息/outbox/观测，可替换（SQLite→Postgres，CI 已有 `pg_platform_tests.sh` 雏形，`ci/jobs/build/job.yml`）。

### 8.2 契约：错误码体系与版本化

- **版本化**：所有新路由统一 `/api/v1/...`；现有 `/api/...` 作为 v0 保留一个迁移窗口，响应头 `X-API-Version`、`Deprecation`/`Sunset`。动作面 `/api/v1/{domain}/actions/{action}` 保留但要求 action 注册表（method+path+schema+幂等+鉴权）单一事实源，避免桥/服务端漂移（S-25）。
- **统一错误体**：`{ "error": "<stable_code>", "message": "...", "request_id": "...", "details": {...} }`，HTTP 状态码与错误码解耦但固定映射：

| HTTP | code 前缀 | 示例 |
|---|---|---|
| 400 | `VALIDATION_*` | `VALIDATION_MISSING_FIELD` |
| 401 | `AUTH_*` | `AUTH_TOKEN_INVALID` / `AUTH_TOKEN_EXPIRED` |
| 403 | `FORBIDDEN_*` | `FORBIDDEN_NOT_MEMBER` / `FORBIDDEN_NOT_OWNER` |
| 404 | `NOT_FOUND_*` | `NOT_FOUND_CONV`（资源不存在与无权限统一 404，避免存在性泄漏） |
| 409 | `CONFLICT_*` | `CONFLICT_IDEMPOTENCY_REUSE` / `CONFLICT_SEQ_GAP` |
| 422 | `UNPROCESSABLE_*` | `WALLET_INSUFFICIENT_BALANCE` |
| 429 | `RATE_LIMITED_*` | `RATE_LIMITED_LOGIN` |
| 501 | `NOT_IMPLEMENTED_*` | `PROVIDER_NOT_CONFIGURED`（保留诚实 501，但需在 OpenAPI 标注） |
| 503 | `DEPENDENCY_UNAVAILABLE_*` | `DEPENDENCY_RATE_STORE` |
| 500 | `INTERNAL_*` | 不泄漏内部细节，仅返 request_id |

- **幂等契约**：写操作统一接受 `Idempotency-Key` 头（或 body 键），服务端以 `(user_id, key)` 为维度存 `request_hash + response + status`，**在业务事务内先占位**（见 8.4）；同键同参重放返回首次状态码与 body（含 seq），同键异参 409。
- **分页契约**：统一 cursor（不透明、base64、含排序键），响应 `{items,next_cursor,has_more}`；历史消息以会话内 `seq` 为游标，废弃全局 rowid 外泄（S-07）。

### 8.3 鉴权模型

- **统一身份域**（收敛 S-23 双轨）：
  - 凭证：不透明 access token（短期，如 15min）+ refresh token（长期、可旋转、可撤销、设备绑定）；token 存 `sessions` 表（现状 `crates/platform/src/db/schema.rs:24-30` 已有 user/expires，需补 `device_id`、`revoked_at`、`refresh_token_hash`、`last_used_at`）。
  - 登录：密码（PBKDF2 现状 `users.pw_algo`，`schema.rs:24-30`；建议升级 Argon2id 并做 rehash）+ 可选 TOTP（已有 `totp_secret/enabled`）+ 风控/限流（统一 `risk_mw` 与 identity 桶，失败阈值/锁定策略集中配置）。
  - 撤销：`POST /api/sessions/{sid}/revoke`、`revoke-others`、`POST /api/devices/{id}/revoke`（已有路由，`sessions.rs:21-23`）需校验属主并在 access token 校验链查撤销状态（短 TTL + 撤销版本号）。
  - 设备绑定：token 绑定 `device_id`/UA/IP 指纹，新设备登录触发 step-up（已有 `/api/account/step-up`、`/api/sessions/step-up`）。
- **授权模型（RBAC + 资源归属）**：
  - 统一 `Authz` 中间件/依赖：`require_member(conv_id)`、`require_group_role(group_id, min_role)`、`require_owner(resource)`，**在路由声明式标注**（如 `#[require(conv_member)]`），替代散落在 handler/domain 的手工判断（治 S-04/S-11/S-29 类漏检）。
  - 群角色矩阵显式化：owner/admin/member，明确「admin 可踢普通成员、不可踢 owner」（解决 S-12），审批/禁言/公告/邀请按角色授权。
  - 资源归属统一 404（不区分不存在/无权限），审计日志记录拒绝事件。
- **信任边界**：user_id 一律从 token 取（现状 `PUT /api/profile` 已做到，`users.rs`），禁止从 body 信任；管理员面 `x-admin-token` 改为独立 admin 身份 + 审计（现状 `auth.rs:171-190`，建议常量时间比较并补 admin 操作审计，S-21）。

### 8.4 幂等与一致性方案

- **统一幂等表**（替代裸 `idempotency` 与事后 `wallet_idem`）：

```sql
CREATE TABLE idempotency_record (
  user_id        TEXT NOT NULL,
  idem_key       TEXT NOT NULL,
  request_hash   TEXT NOT NULL,
  response_code  INTEGER NOT NULL,
  response_body  TEXT NOT NULL,
  status         TEXT NOT NULL DEFAULT 'in_flight', -- in_flight|done|failed
  created_at     INTEGER NOT NULL,
  updated_at     INTEGER NOT NULL,
  PRIMARY KEY (user_id, idem_key)
);
```

  - 写事务内 `INSERT ... ON CONFLICT DO NOTHING` 占位：并发同键只有一个进入业务，其余等待/读结果；业务与幂等行**同一事务提交**（根治 S-05/S-06/S-17）。
  - TTL 清理任务（参照钱包 24h，`domain/wallet.rs:243-247`），`(user_id,key)` 复合键消除跨用户碰撞（S-04）。
- **消息 seq 与跨表事务**：
  - 信箱 `owner_seq` 作为会话内唯一权威序号（现状机制正确，`message/src/store/tx.rs`）；归档 `messages.seq` 改为内部全局自增、**不进 API 响应**（S-07）。
  - 消息写入在**同一本地事务**内完成：信箱行 + 归档行（若同库）+ 会话 `last_message/last_msg_at/unread` + outbox 投递任务；跨库时用 **outbox + 幂等消费** 保证最终一致，镜像失败进死信/对账（治 S-03/S-08/S-10）。
  - 重复 `msg_id` 命中时返回首次完整响应（含权威 seq），并发由唯一索引 + 事务占位串行化。
- **未读权威源**：信箱 read cursor 覆盖 direct/group（补齐 `domain/read.rs:12-14` 注释中的缺口，S-09），或在会话表维护 `unread` 并与消息同事务更新。
- **群成员缓存**：缓存条目带 `version`，成员变更在事务提交后发布失效事件（Redis pub/sub 或 DB 轮询版本号），多实例一致（S-18）。
- **迁移机制**：平台库保留版本化迁移（`storage/migrate.rs` 模式推广到 core 归档库，S-20）；所有迁移在事务内、可回滚脚本、启动时校验 `schema_migrations` 与代码期望版本。

### 8.5 可观测性

- **请求 id**：中间件生成/透传 `X-Request-Id`，写入响应头、结构化日志、审计、错误体（治 S-21）。
- **结构化访问日志**：method/path/status/耗时/actor（脱敏 user_id 哈希）/request_id；不记 body 明文与 token（治 S-22）。
- **Metrics**：复用 `/metrics`（`feature_apps.rs:167-171`）补 HTTP 计数器/延迟直方图、幂等命中/冲突、seq 回退率、信箱镜像失败、限流拒绝、501/503 计数；`/metrics` 保持 admin 门控（现状 `feature_apps.rs:63-70`）。
- **Trace**：OpenTelemetry 传播 traceparent，串联 HTTP→hub→DB→outbox；关键写操作（转账、发红包、群管理、管理员）入审计表，**强制审计**（去掉 `X-Wxlike-Command` opt-in，`audit_mw.rs:28-37`），审计含 actor/action/target/request_id/结果/时间。
- **健康检查**：`/health` 区分 liveness/readiness（DB、信箱、对象存储、限流存储依赖），降级内存模式（`content_mount.rs:96,106`）在 readiness 中显式暴露。

### 8.6 测试策略

- **契约测试**：每个路由的 method/path/鉴权/请求响应 schema/错误码/幂等重放纳入 OpenAPI + 自动化契约测试（桥与服务端共享 schema，治 S-25/S-26 漂移）。
- **IDOR 矩阵测试**：对 §4 每个资源口用「用户 A token 访问用户 B 资源」断言 403/404；群角色矩阵（owner/admin/member/外人）参数化。
- **幂等/并发测试**：同键并发 N 请求断言仅一次业务副作用、响应一致（含 seq）；异参 409；崩溃在业务提交与幂等落库之间（注入故障）验证不双写（治 S-05/S-06）。
- **seq/事务测试**：并发发送断言会话内 seq 连续无洞、重复 msg_id 不消耗 seq；归档/信箱镜像失败注入验证 outbox 补偿与历史游标不回退全局 rowid（治 S-03/S-07）。
- **迁移测试**：从旧版本库升级到最新，校验 `schema_migrations`、数据保留、老消息回填信箱（治 S-20）。
- **集成测试**：从 `Platform::in_memory()`（现状 `server/tests/commerce_actions.rs:450`）扩展到真实临时文件 SQLite + 可选 Postgres（`ci/jobs/build/pg_platform_tests.sh` 已有雏形）；CI server job 除 Docker 冒烟（`ci/jobs/server/job.yml`）外跑 `cargo test` 与上述用例。
- **占位一致性测试**：断言所有 501 路由在无凭据时返回稳定错误码且不产生副作用；`DELETE /api/mini-installs` 等恒成功口改为断言语义（S-24）。

### 8.7 目录结构与关键类型草案

```
server/
  src/
    main.rs                 # 启动、密钥校验、迁移、依赖装配
    app.rs                  # build_app：Router 组合根（替代 feature_apps.rs）
    middleware/
      request_id.rs
      authz.rs              # require_member/require_group_role/require_owner
      audit.rs              # 强制审计（替代 opt-in audit_mw）
      rate_limit.rs
      error.rs              # 统一错误体 + 状态码映射
    routes/
      v1/
        messages.rs         # /api/v1/conversations/{id}/messages, send, recall, forward
        conversations.rs    # GET /api/v1/conversations（补 S-26）
        drafts.rs           # 会话草稿（补 S-26）
        groups.rs
        identity.rs
        wallet.rs
        content.rs
        media.rs
        admin.rs
    application/
      message/
        send_message.rs     # 幂等占位 + 事务 + outbox
        history_page.rs
      group/
      identity/
      wallet/
    domain/
      conversation/mod.rs   # Conversation/Message/Seq 聚合与不变量
      group/mod.rs
      identity/mod.rs
      wallet/mod.rs
    infra/
      sqlite/ (platform/core/message 仓储)
      postgres/
      cache/
      object_store/
      outbox/
      observability/
crates/
  wxlike-protocol/          # 共享 DTO/错误码/OpenAPI 类型（桥与服务端共用）
  wxlike-platform/          # 身份/群/好友/钱包领域（去 axum 依赖的领域核心）
  wxlike-message/           # 信箱/seq
  wxlike-core/              # 归档存储（迁移版本化）
  wxlike-net/               # hub/WS/outbox
  features/*/               # content/favorites/search/media/...（端口+适配器）
```

关键类型草案：

```rust
// 统一错误
pub struct ApiError { pub code: &'static str, pub status: StatusCode,
                      pub message: String, pub request_id: String,
                      pub details: serde_json::Value }

// 鉴权上下文（从 token 解析，禁止 body 信任）
pub struct Principal { pub user_id: UserId, pub session_id: SessionId,
                       pub device_id: Option<DeviceId>, pub roles: Vec<Role> }

// 资源归属声明式守卫
pub trait RequireResource { fn authorize(&self, p: &Principal) -> Result<(), ApiError>; }
// 例：ConvMember(conv_id) / GroupRole(group_id, min_role) / ResourceOwner(kind,id)

// 幂等记录（事务内占位）
pub struct IdempotencyRecord { pub user_id: UserId, pub key: IdemKey,
    pub request_hash: String, pub status: IdemStatus,
    pub response_code: u16, pub response_body: Vec<u8> }

// 消息发送结果（首次与重放一致，含权威 seq）
pub struct SendResult { pub msg_id: MsgId, pub conv_id: ConvId,
    pub seq: i64, pub sent_at_ms: i64, pub body: MessageBody, pub kind: MessageKind }

// 会话内游标（废弃全局 rowid）
pub struct MessageCursor { pub conv_id: ConvId, pub before_seq: Option<i64> }

// 统一分页
pub struct Page<T> { pub items: Vec<T>, pub next_cursor: Option<String>, pub has_more: bool }
```

---

## 9. 跨域接口事实：桌面 / Android 必须跟着改的契约点

> 以下为服务端审计确认、**桌面（`ui/src-tauri` + `apps/desktop-web`）与 Android 必须同步适配**的点；按改动优先级排列。

1. **会话列表/置顶/免打扰/草稿需要服务端权威契约（S-26）**：当前桌面 `messaging.conversations.list` 读本地 SQLite（`messaging.inc:426`），pin/mute 写本地 KV（`messaging.inc:22-39`），draft 写本地 KV。服务端补 `GET /api/v1/conversations`（含 `pinned/muted/unread/last_message`）、`PUT /api/v1/conversations/{id}/pin|mute`、`/api/v1/conversations/{id}/drafts` 后，桌面桥需从「本地投影」切换为「服务端权威 + 本地缓存」，并处理多端冲突与离线队列。
2. **发送响应补 seq（S-02）**：`POST /api/conv/{conv}/send` 响应将增加 `seq/sent_at_ms/body/kind`；桌面发送成功后应直接用响应 seq 落库/排序，不再依赖回拉历史或客户端 `next_seq()` 兜底；重放响应与首次一致（同 seq）。
3. **历史游标统一为会话内 seq（S-07）**：`GET /api/history/{conv_id}` 的 `before_seq/next_before_seq` 必须始终是信箱 `owner_seq`；桌面不得把归档全局 `row.seq` 当游标。老数据回填信箱期间需兼容双游标过渡。
4. **未读权威源切换（S-09）**：直聊/群 `GET /api/conv/{conv}/unread` 当前恒 0（`domain/read.rs:12-14`），服务端补齐后桌面未读红点/总数应改读服务端，移除本地推算的不一致逻辑。
5. **群改名/审批读/群二维码（S-14/S-13/S-27）**：服务端补 `PUT /api/groups/{id}`、`GET /api/groups/{id}/approval`、群二维码载荷后，桌面需放开当前禁用控件（`group-settings.tsx:388-413,470-489,588-604`）并接桥 action（当前桥 `relations.inc:389-392,613-626` 显式 NotImpl）。
6. **通话契约收敛（S-15）**：旧 `/api/call/{conv}/*`（`call.rs:20-33`）与 G09 `/api/calls/*`（`calls_mount.rs:35-50`）二选一；桌面 `call.*` 当前未接（矩阵 #50），需在服务端媒体平面落地后按统一契约接入，避免误调旧面得到无媒体通话。
7. **身份双轨合并（S-23）**：`/api/login`+`/api/sessions/refresh` 与 `/api/login/challenge`+`/api/auth/refresh`（`identity_mount.rs:88,108`）统一后，桌面 `identity.session.login/restore` 与扫码登录需迁移到单一 token/刷新/撤销模型；refresh token 旋转与设备绑定需桌面持久化与并发刷新处理。
8. **幂等键维度与冲突语义（S-04/S-05）**：建群幂等键改为 `(user,key)` 后，桌面生成的 `Idempotency-Key` 需保证用户维度唯一；钱包/红包同键异参将稳定返回 409，桌面需按 `CONFLICT_IDEMPOTENCY_REUSE` 提示而非重试。
9. **小程序安装/更新（S-28/S-24）**：`POST /api/mini-installs` 与 `app.update.check` 落地前，桌面保持诚实禁用；`DELETE /api/mini-installs/{app_id}` 语义将从恒成功改为 `{removed}`/404，桌面卸载流程需处理「本就未安装」。`GET /api/miniapps` 数据源从单机 JSON 改为服务端目录后，桌面缓存与离线策略需调整。
10. **公众号/文章能力对齐（S-25）**：服务端已有 `/api/publishers*`、`/api/articles*` 与 `/api/v1/content/actions/official.*`（`articles.rs:20-31`、`feat/content/src/http.rs:93-136`），桌面 win UI 目前无入口（矩阵 #80）；若产品要上公众号，桌面需新增页面并把桥 `official.*` 从「登记/阻塞」改为真实转发（`domains/content.inc:68-86` 已具备转发骨架）。
11. **错误码与版本化**：统一 `/api/v1` 与稳定 `error` code 后，桌面 `status_error`/`BridgeError` 映射（`domains/content.inc:84` 等）需按新错误码表更新，避免把 404/409/503 一律当通用错误。
12. **媒体分片双轨统一（#29）**：`/api/v1/uploads/{id}/chunks`（feature media）与 `/api/v1/uploads/{upload_id}/parts`（server 适配，`media_mount.rs:133-134`）需合并为一套分片协议，桌面 `media-api.ts` 与 Android 上传 SDK 同步。

---

## 附：未验证项与审计方法说明

- **未逐行验证的域层**：`groups_admin` 各写方法委托的 `domain/groups_admin.rs` 鉴权（S-11 mention-all、visibility/dissolve）、`friends`/`relations` 好友关系 SQL 校验、社区/频道/角色域层归属、`risk_mw` 登录限流阈值与 `admin_ok` 是否常量时间比较、`crates/video` 与 `service-catalog` handler 鉴权（路由已列，handler 未逐一读）。这些建议在重构前补针对性 IDOR/鉴权测试（§8.6）。
- **未运行**：按纪律未启动服务、未跑 `cargo test`/`cargo build`；所有结论来自静态阅读与路由注册脚本解析（399 个 `.route(` 注册点，去重后覆盖上表）。行号基于 `9fe3a6d` 工作树，后续提交可能漂移。
- **矩阵抽样**：A 表 82 项计数脚本复核通过（70/1/11）；B 表 50 项未脚本复算（宽表结构），仅核对 §0 复跑命令。
- **证据来源**：`server/src/**`、`crates/platform/src/**`、`crates/core/src/**`、`crates/message/src/**`、`crates/net/src/**`、`crates/features/**`、`crates/video/src/**`、`crates/service-catalog/src/**`、`ui/src-tauri/src/core_bridge/**`、`docs/win-action-matrix.md`、`docs/win-real-demo-inventory.md`、`ci/jobs/server/job.yml`、`ci/jobs/build/job.yml`。
