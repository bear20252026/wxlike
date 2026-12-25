# G14 运营管理台（adminx 后端 + apps/admin 前端）实现计划与交付清单

> **历史实施记录（非现行计划）**：现行架构与执行计划以 [architecture/current-state.md](../architecture/current-state.md) 与 [architecture/roadmap.md](../architecture/roadmap.md) 为准；本文保留作模块契约/证据参考。

> 范围（本会话独占写权限内实际改动）：
> - `crates/admin/**`：仅补 1 条只读路由（`g14/commerce.rs`、`g14/mod.rs`，+26 行），**未重写既有 73 个 rs 文件**；
> - `apps/admin/**`：**新建** Vite + React 18 + TypeScript 管理台骨架（登录 / 布局 / 五个页面）；
> - `docs/plan/admin.md`：本文件；
> - `integration-requests/G14/**`：五张卡 + 顺序契约请求在 HEAD 已完整，本会话**未改**。
>
> **第 2 轮收尾（同一白名单内）**：① adminx 内嵌托管 `apps/admin/dist`（静态目录 + `/assets/*` +
> 非 `/api` SPA fallback + 缺目录 503 `ADMIN_WEB_DIR_MISSING`，保留旧内联页兜底）；
> ② 申诉工单（GovernancePage `CasesSection`）与作业（OperationsPage `JobsCard`）接真实 `limit/offset`
> 分页器；③ 新增 `crates/admin/tests/g14_web_static.rs` harness 钉住静态托管三条行为。
>
> 未触碰：`ui/src-tauri/**`、`apps/desktop-web/**`、根 `Cargo.toml`、`server/src/lib.rs`、
> `crates/api/**`、`server/src/*_mount.rs`、`contracts/lock-policy*`、`scripts/**`、其他组 crate。
> 不 reset、不覆盖他人未提交改动、不 commit、不 push。
>
> 契约唯一真相：`integration-requests/G14/G14-0{1..5}.yaml`、`integration-requests/G14/176-admin-authn-order.yaml`、
> `crates/admin/src/g14/mod.rs`（路由总装）、`crates/admin/tests/g14_0{1..5}_*.rs`（HTTP 契约测试）。
> 快照状态：`docs/full-platform-delivery/progress-snapshot.json` cards[72..76] 五卡均为 `PARTIAL`
> （PARTIAL 的剩余面主要是跨组上游端点与 G00/G16/G17 注册，不是 admin 侧缺代码，见 §6）。

---

## 0. 本次落地结论（先看）

- **后端五卡域代码在 HEAD（985d08d）已成型并通过 `cargo check -p wxlike-admin`（exit 0）**：
  身份/RBAC/审计、用户设备群申诉、内容小程序服务发布、商户卡券资金对账、作业隐私可观测，
  均为真实 SQLite 事务 / 哈希链 / 状态机 / 两阶段确认，不是内存假装；`crates/admin/tests/g14_01..05`
  五组集成测试钉住 HTTP 契约。本会话**核验通过、未重写**。
- **本次唯一后端增量**：G14-04 卡券只读 HTTP 口 `GET /api/g14/commerce/cards`。
  服务层 `CommerceService::cards(merchant_id)` 与 SQLite `list_cards` 早已存在，唯独没挂路由，
  管理台无法经 HTTP 读卡券；本次补上（只读，不开放发行/核销写口，理由见 §1.4）。
- **本次新建 `apps/admin`**：真实可构建的 Vite+React+TS 管理台，五个页面**只调用** `crates/admin`
  暴露的 `/api/g14/*` 与 `/api/login` 等真实路由；无任何写死表格假数据，空结果显示真实空态，
  错误原样展示后端 `{error}` 消息与 HTTP 状态码，缺失能力显示真实 `NOT_IMPLEMENTED`/403。
- **自检真实结果**（详见 §5）：`cargo check -p wxlike-admin` exit 0；`npm install` exit 0；
  `npx tsc --noEmit` exit 0；`npm run build` exit 0。按任务要求**未跑**全仓 `cargo test`/`--all-targets`。
- **第 2 轮增量**：adminx 现可直接托管 `apps/admin/dist`（`WXLIKE_ADMIN_WEB_DIR` 或回退仓库内 dist，
  缺目录显式 503、不 panic，旧 `/` 内联页在未配置时保留）；申诉与作业列表接真实分页器。
  静态托管三条验收（`GET /`→index.html、`GET /some/spa/route`→index.html、`GET /api/nonexistent`→JSON 404）
  由 `g14_web_static` harness 真实跑通（3 passed），详见 §7。
- **第 3 轮增量**：隐私请求列表接真分页（`page` + 兼容 `requests`，非法分页 400 `PAGINATION_INVALID`）；
  管理台独立 audience 落地为门内 401 `AUDIENCE_MISMATCH`（`WXLIKE_ADMIN_AUDIENCE` 默认 `admin`）；
  新增 G00 服务端挂载入口 `wxlike_admin::mount::{router,registration_descriptor}` 与
  `GET /api/admin/registration` 自省（未登记 200 `available:false/G00_REGISTRATION_PENDING`，
  显式 `WXLIKE_ADMIN_REGISTRATION_ID` 才 `available:true`，不伪造、不改 G00 文件）。详见 §8。
- **第 4 轮增量**：登录成功（含 TOTP）改用平台 `issue_admin_session_pair` 签发 `audience=admin` 会话对
  （响应 `{access_token,refresh_token,expires_at,audience,sid}`，无平台句柄时诚实回退 `platform:false`）；
  新增 `POST /api/admin/auth/refresh`（一次性/重放事务吊销 sid 链、user→admin 隔离 401；第 4 轮曾因平台
  缺公开旋转面返回诚实 501，**第 5 轮已接 `rotate_session_refresh_scoped` 真实旋转，见 §9.2**）与
  `POST /api/admin/auth/revoke`（幂等 200/404/403）；
  前端会话字段对齐、401 单飞续期一次、失败清会话回登录且不循环。详见 §9。
- **第 5 轮增量**：`POST /api/admin/auth/refresh` 从 501 改为真实调用平台 admin audience scoped 旋转；
  成功回同形状新对（同 sid、新 refresh），错误映射 `REFRESH_REPLAYED`/`REFRESH_INVALID`/`AUDIENCE_MISMATCH`/
  `ADMIN_REFRESH_UNAVAILABLE`，重放同步本地桥接删除与台账；测试补成功旋转、重放同 sid access 失效、
  user 链不消费、并发唯一成功。详见 §9.2/§9.6。

---

## 1. 五张卡 → 实现映射

### 1.1 G14-01 管理身份、RBAC 与审计（`crates/admin/src/{accounts,rbac,auth,audit,http/session.rs,g14/identity.rs}`）

- **管理员账号**：`accounts/`（`AccountStore`，argon2 口令哈希、登录失败退避 `throttle.rs`、
  本地 TOTP `accounts/totp.rs`：enroll/confirm/disable）。建号**没有 HTTP 接口**，只能由
  `wxlike-admin account add|passwd|disable|enable|totp-init|totp-confirm` 子命令在服务端完成
  （argv 不接收口令，只从 `WXLIKE_ADMIN_NEW_PASSWORD` 环境变量读），避免后台自造管理员。
- **角色 / 权限点**：`rbac.rs::Role` 五角色（`superadmin / moderator / publisher / finance / viewer`）；
  `auth.rs` 定义 `Resource`（Identity/Case/Content/MiniApp/Service/Merchant/Order/Refund/Recon/Journal/
  Job/Privacy/Health/Audit）× `Action`（Read/Write/Destructive/ExportPii/SignPackage/ApproveMoney），
  `grants()` 给出角色矩阵；`GET /api/g14/auth/matrix` 返回 `{grants, roles, step_up_ttl_ms}`。
- **会话与二次验证**：`POST /api/login`（账号口令 + 可选 TOTP）、`GET /api/me`、`POST /api/logout`；
  静态只读 `WXLIKE_ADMIN_TOKEN` 只能读、不能写（`AdminAuth` 提取器 + 路由层 gate，写动作要求会话）。
  敏感动作步进验证 `POST/GET /api/g14/session/stepup`：默认 15 分钟窗口，仅对
  `Destructive / ExportPii / SignPackage / ApproveMoney` 四类强制（`auth.rs::StepUp`）。
- **审计**：`audit.rs` 审计表由触发器拒 UPDATE/DELETE（append-only），每行 `prev_hash/hash` 成链，
  脱敏键（message/content/body/ciphertext/secret/token/password/phone 等整值 `[redacted]`）；
  `GET /api/g14/audit`（actor/action/object_id/outcome/limit/offset 过滤）、
  `GET /api/g14/audit/verify`（链完整性、断裂位置、`append_failures`）。越权尝试也写 `g14.denied`。
- **NOT_IMPLEMENTED（如实登记）**：
  - **SSO / OIDC / SAML 供应商适配器不存在**：adminx 无外部身份供应商模块，登录页明确提示
    “不提供 SSO，仅本地账号密码 + 可选 TOTP”。供应商接入属 G00 身份域，落地前不伪造登录方式。
  - 网关层独立 audience 拦截待 `REQ-G00-02`（当前由 adminx 进程内 gate 兜底）。

### 1.2 G14-02 用户、设备、群与申诉管理（`crates/admin/src/identity/**`、`g14/identity.rs`）

- **申诉/举报工单状态机**：`open → triaged → actioned → closed`，旁路 `open/triaged → rejected → closed`
  （`identity/model.rs::CaseState::can_transition_to`，刻意禁止 `open → actioned`，处置前必须认领写理由）。
  路由：`GET/POST /api/g14/identity/cases`、`GET /cases/{id}`、`POST /cases/{id}/transition`
  （body `{state, reason, assignee?}`）。
- **危险处置（两阶段确认 + 独立权限点 + 审计）**：
  - 用户封禁/解封 `POST /identity/users/{id}/suspend|unsuspend`（`Identity.Destructive`，step-up）；
  - 设备踢出 `POST /identity/devices/{id}/revoke`；
  - 群治理 `POST /identity/groups/{id}/govern`（`action=freeze/unfreeze/transfer/dissolve`）；
  - 批量封禁 `POST /identity/batch`（预览 → 一次性 confirm 令牌 → 复用 jobs 域幂等作业，回执含
    total/succeeded/failed/skipped 与逐条结果）。
  - 第一发不带 `confirm` 只回预览（对象元数据投影 `current`、`dropped_fields`、`content_visible`、
    确认令牌指纹/过期），第二发带 `confirm` 才执行；令牌单次、绑定动作+对象+理由+时长摘要。
- **隐私边界**：后台不持有 E2EE 消息明文，预览投影固定 `content_visible = "none: 后台不持有消息明文，也不请求它"`，
  不提供绕过加密的读取口；误封可解封并全程留痕。
- **NOT_IMPLEMENTED / 跨组依赖**：用户/设备/群/会话的**真实域侧动作**经 `identity/upstream.rs`
  端口转发，当前为冻结契约下的本地 fixture；G02-05（设备/群/会话域 HTTP 端点）合入后替换适配器，
  管理台路由与前端无需改。

### 1.3 G14-03 内容、小程序与服务发布审核（`crates/admin/src/publishing/**`、`g14/publishing.rs`）

- **审核队列与规则**：`GET /publishing/rules`（content/mini/service 三域规则版本）、
  `GET /publishing/queue?kind=&state=`、`POST /publishing/submissions`（`{kind,subject_id,version,idem}`，
  归因只取会话 actor，客户端多塞 `submitted_by` 被 serde 忽略）、
  `POST /publishing/items/{id}/decide`（`approve/reject/take_down/restore` + 必填 reason）。
- **小程序发布状态机（签包与发布权限分离）**：
  `GET/POST /publishing/mini/{app}/releases`（创建带 `idem` 幂等键，重试不重复建版本）、
  `POST /mini/releases/{id}/sign`（`MiniApp.SignPackage` + step-up，审核角色无此权）、
  `/publish`（`MiniApp.Write`）、`/revoke`（`Destructive` + reason + step-up）、`/reconcile`（灰度/撤回对账）。
- **服务目录配置**：`GET /publishing/services`、`PUT /publishing/services/{id}`（`ServicePatch`：
  title/category/regions/enabled/key_ref）；`key_ref` 只接受 `vault://` 引用，**拒绝明文密钥**，
  响应只回引用与 `secret_configured`，不回密钥本体。
- **实体关联**：审核单/版本通过 `subject_id`/`app_id` 关联 G05（内容）、G08（小程序）、G07（服务），
  管理台不复制其数据模型。
- **NOT_IMPLEMENTED / 跨组依赖**：下架后 Feed/目录/启动授权的**真实同步**依赖 G05/G08/G07 域侧端点
  （`publishing/upstream.rs` 端口当前 fixture）；灰度实际下发由上游执行，adminx 只做审核与状态留痕。

### 1.4 G14-04 商户、卡券、资金与对账台（`crates/admin/src/commerce/**`、`g14/commerce.rs`）

- **只读对账视图**：
  - `GET /commerce/merchants`（付款资料掩码 `payout_masked`）；
  - **`GET /commerce/cards?merchant_id=`（本会话新增）**：卡券 id/商户/名称/面值/状态/发行时间；
  - `GET /commerce/orders?merchant_id=&state=&limit=&offset=`（内外单号、金额、币种、状态）；
  - `GET /commerce/orders/export.csv`（会话鉴权下载，CSV 单元格做公式注入防护 `csv_cell`）；
  - `GET /commerce/refunds`、`GET /commerce/recon?batch=`、`GET /commerce/journal`。
- **差异挂起（不改历史分录）**：`POST /commerce/recon/{id}/resolve`（`decision=matched/adjusted/ignored`
  + 必填 note，仅 `open` 可处理，重复处理被拒）。
- **退款与补账（审批制）**：`POST /commerce/orders/{id}/refunds`（金额/理由/幂等键）、
  `POST /commerce/refunds/{id}/approve`（`Order.ApproveMoney` + step-up；超阈值双人审批，
  幂等命中直接返回首次结果）；`POST /commerce/journal` 追加**借贷平衡**分录（`entry_no` 幂等，
  不平拒绝），历史分录归 G06 不可变账本，管理台只追加审批分录、不提供编辑余额/改历史的接口。
- **商户级 scope**：`as_merchant=` 仅 superadmin 可用（`scope_of` interim），商户自助账号 scope 绑定待落地。
- **有意不开放的写口**：卡券发行 `issue_card` / 核销 `redeem_card` 服务方法存在，但**不挂管理台 HTTP**
  ——卡券发行/核销是 G06/商户自助运营动作，后台不应绕过账本与商户归属直接改卡状态；管理台对账面只读。
- **NOT_IMPLEMENTED / 跨组依赖**：
  - **提现（withdrawal）查询面未在 adminx 暴露**：提现账本与状态机 owner 是 G06-03，待其域侧只读投影/端点合入后补路由；
  - 商户级数据 scope（`REQ-G0X-merchant-account-scope`）未落地，当前 `as_merchant` 仅 superadmin 临时口径；
  - 退款出账的真实支付通道由 G06 支付端口提供，未配置时失败关闭（不回成功）。

### 1.5 G14-05 运营作业、隐私请求与可观测（`crates/admin/src/jobs/**`、`g14/jobs_privacy.rs`、`jobs/health.rs`）

- **作业批处理**：`GET /jobs?kind=&state=`（分页）、`POST /jobs/{id}/retry`（仅 failed/cancelled，
  重试走原域幂等命令、不重复创建）、`POST /jobs/{id}/cancel`（仅 queued/running，取消有终态）；
  批量封禁复用同一作业域，回执含 `payload.receipt`。
- **隐私请求状态机与合规留痕**：`GET /privacy/requests?user_id=`、`POST /privacy/requests`
  （`kind=export|delete`；export 需 `ExportPii`、delete 需 `Destructive`，均 step-up）、
  `POST /privacy/requests/{id}/refresh`（复读域侧终态并取回产物证据）、
  `POST /privacy/requests/{id}/fulfill`（交付说明留痕）、
  `GET /privacy/requests/{id}/download?token=`（**公开精确放行**：申请者凭一次性 `download_token`
  取件，令牌单次、未交付 422、重复使用 403，响应 `no-store`）。
- **可观测只读入口**：`GET /api/g14/health/summary` 返回 `{ok, audit_chain_ok, audit_broken_at,
  audit_entries, uptime_ms, counts, withheld}`；只给脱敏计数与链状态，`withheld` 显式列出被隐藏的敏感项，
  不泄漏配置 secret；管理 API 有 `throttle.rs` 限流，不提供任意 shell / 配置写口。
- **NOT_IMPLEMENTED / 跨组依赖**：转码/推送/同步/导入等作业的**真实执行器**在各业务域，
  `jobs/upstream.rs` 当前为端口 fixture，待 G02/G05/G07/G08 作业端点合入；隐私导出产物的真实数据
  抽取依赖 G02/G06 等域侧导出能力。

---

## 2. HTTP 路由清单（adminx，`crates/admin/src/g14/mod.rs` 总装 + `http/mod.rs` 会话面）

| 分组 | 方法/路径 | 权限点 / 说明 |
| --- | --- | --- |
| 会话 | `POST /api/login`、`GET /api/me`、`POST /api/logout` | 公开登录；会话查询/退出 |
| 二次验证 | `POST/GET /api/g14/session/stepup` | 会话 + TOTP 验码开窗口 / 查窗口 |
| 身份矩阵 | `GET /api/g14/auth/matrix` | 登录可读，角色×资源×动作矩阵 |
| 审计 | `GET /api/g14/audit`、`GET /api/g14/audit/verify` | `Audit.Read`；链校验 |
| 健康 | `GET /api/g14/health/summary` | `Health.Read`，脱敏摘要 |
| 申诉工单 | `GET/POST /api/g14/identity/cases`、`GET /cases/{id}`、`POST /cases/{id}/transition` | `Case.Read/Write` |
| 用户/设备/群 | `POST /identity/users/{id}/suspend|unsuspend`、`/devices/{id}/revoke`、`/groups/{id}/govern`、`/identity/batch` | `Identity.Destructive` + step-up，两阶段 confirm |
| 内容审核 | `GET /publishing/rules`、`GET /publishing/queue`、`POST /publishing/submissions`、`POST /publishing/items/{id}/decide` | `Content.Read/Write` |
| 小程序 | `GET/POST /publishing/mini/{app}/releases`、`POST /mini/releases/{id}/sign|publish|revoke|reconcile` | `MiniApp.Write`；签包 `MiniApp.SignPackage` + step-up；撤回 `Destructive` |
| 服务 | `GET /publishing/services`、`PUT /publishing/services/{id}` | `Service.Read/Write`，key_ref 仅 `vault://` |
| 商户资金 | `GET /commerce/merchants`、`GET /commerce/cards`（**新增**）、`GET /commerce/orders`、`GET /commerce/orders/export.csv` | `Merchant/Order.Read`；CSV 鉴权下载 |
| 退款/对账/账 | `POST /commerce/orders/{id}/refunds`、`GET /commerce/refunds`、`POST /commerce/refunds/{id}/approve`、`GET /commerce/recon`、`POST /commerce/recon/{id}/resolve`、`GET/POST /commerce/journal` | 退款申请 `Order.Write`；审批/差异/补账 `ApproveMoney` + step-up |
| 作业 | `GET /jobs`、`POST /jobs/{id}/retry|cancel` | `Job.Read/Write` |
| 隐私 | `GET/POST /privacy/requests`、`POST /privacy/requests/{id}/refresh|fulfill`、`GET /privacy/requests/{id}/download` | `Privacy.Read/Write/ExportPii/Destructive`；download 凭一次性 token 公开 |

> 顺序契约：所有会读 body 的写路由都登记在 `crates/admin/tests/g14_01_authn_order.rs::BODY_ROUTES`，
> 未认证请求必须停在 401/403（不得先到 422 泄漏字段名）。本次新增的 `GET /commerce/cards` 不读 body，
> 无需登记该表；若后续给卡券加写路由，必须同步登记。

---

## 3. `apps/admin` 前端工程（本次新建）

### 3.1 技术栈与运行

- Vite 5 + React 18 + TypeScript 5（strict）+ react-router-dom 6（HashRouter，避免静态托管刷新 404）；
  无第三方 UI 库，样式集中在 `src/styles.css`，降低依赖与构建风险。
- 本地开发：`cd apps/admin && npm install && npm run dev`（监听 `127.0.0.1:5174`），
  Vite 把 `/api` 代理到 `http://127.0.0.1:8090`（可用 `VITE_ADMIN_API_TARGET` 覆盖）；
  #683 起后端为嵌入 `wxlike-server` 的 admin 回环监听器，优先 `scripts/dev-local-server.sh`
  （自动设 `WXLIKE_ADMIN_TOKEN=dev-local-admin-token`）；也可
  `WXLIKE_ADMIN_TOKEN=<token> WXLIKE_ADMIN_HTTP=127.0.0.1:8090 cargo run -p wxlike-server`，
  并用 `wxlike-admin account add --name <u> --role superadmin` 建号（CLI 二进制保留）。
- 构建：`npm run build`（先 `tsc --noEmit` 再 `vite build`）；类型检查 `npx tsc --noEmit`。

### 3.2 目录结构

```
apps/admin/
├── package.json / package-lock.json / tsconfig.json / vite.config.ts / index.html / .gitignore
└── src/
    ├── main.tsx                # 入口
    ├── App.tsx                 # HashRouter + 登录守卫 + 五条路由
    ├── styles.css
    ├── api/
    │   ├── client.ts           # 唯一 HTTP 出口：Bearer 头、ApiError、CSV 下载、隐私取件 URL
    │   ├── types.ts            # 与后端 serde 字段对齐的最小类型
    │   └── useAsync.ts         # useAsync（只读）/ useMutation（写，含 busy/error/data）
    ├── auth/session.tsx        # AuthProvider：启动 /api/me 恢复会话、login/logout
    ├── components/
    │   ├── Layout.tsx          # 侧边导航 + 顶栏（步进条 + 身份徽标 + 退出）
    │   ├── StepUpBar.tsx       # 全局 TOTP 步进验证状态与验码
    │   ├── TwoStage.tsx        # 危险动作两阶段（预览 token → 确认执行）通用组件
    │   └── ui.tsx              # Card/Button/Field/Table/Pagination/JsonView/Notice/ErrorBox…
    └── pages/
        ├── Login.tsx           # 登录页（明示无 SSO、本地账号 + 可选 TOTP）
        ├── IdentityAuditPage.tsx   # G14-01：权限矩阵 + 审计检索 + 链校验
        ├── GovernancePage.tsx       # G14-02：申诉工单状态机 + 封禁/设备/群/批量两阶段
        ├── PublishingPage.tsx     # G14-03：规则/队列/决策 + 小程序版本 + 服务配置
        ├── CommercePage.tsx        # G14-04：商户/卡券/订单/CSV/退款/差异/平衡分录
        └── OperationsPage.tsx      # G14-05：作业重试取消 + 隐私请求 + 健康摘要
```

### 3.3 数据纪律（对应任务要求）

- **只调真实路由**：所有表格/表单数据来自 `api.get/post/put('/api/g14/...')`，无 mock、无写死行；
  空结果渲染“真实空结果”空态，加载/失败/重试齐备。
- **错误如实呈现**：后端错误信封为 `{error: "中文消息"}`（`crates/admin/src/error.rs`），
  客户端解析为 `ApiError(status, message)`；401 清会话回登录页，403 显示权限/步进提示，429/502 原样展示。
- **危险动作两阶段**：封禁/解封/踢设备/群治理/批量封禁统一走 `TwoStage`，先预览（后端投影 + 一次性令牌）
  再确认；前端不缓存确认令牌、不绕过后端指纹校验。
- **步进验证**：顶栏 `StepUpBar` 全局可见，敏感写被后端拒（MfaRequired）时可就地验码后重试。
- **隐私取件**：`download_token` 仅在创建响应中出现一次，页面提供复制与浏览器取件链接（公开路由），
  不把令牌写进 localStorage。
- **登录页诚实声明**：无 SSO/OIDC/SAML（`NOT_IMPLEMENTED`），管理员账号由 CLI 创建，静态只读 token 不能登录。

---

## 4. 待注册 / 跨组事项（G00 / G16 / G17 / 部署）

> R1 桌面桥臂**不需要**为管理台新增：`apps/admin` 是纯 HTTP 前端，直连 adminx 的 `/api/g14/*`。
> 但以下“服务端挂载 / 注册 / 部署”事项需 G00 与运维执行（本会话被禁止改 `server/src/**` 与根 `Cargo.toml`）：

1. **REQ-G00-02-register-admin-audience（G00-02，硬依赖）**：在全局身份契约登记 adminx 独立 audience
   （`admin_session`/`operator`），网关层拒绝 `wxu_` 用户令牌，避免 adminx 端口被直接暴露时仅靠进程内 gate。
2. **REQ-G00-03-audit-schema-numbering（G00-03，硬依赖）**：给 adminx 的 `0001` 迁移（`PRAGMA user_version=1`，
   只动 `adminx.db`、不碰平台库）登记串行 schema 编号，避免与平台迁移撞号。
3. **REQ-G16-ci-g14-tests（G16）**：CI 增加
   `cargo test -p wxlike-admin --lib --test g14_01_auth_audit --test g14_02_identity --test g14_03_publishing
   --test g14_04_commerce --test g14_05_jobs`；五卡验收面全在这批 HTTP 路由测试里，无需外部服务。
4. **REQ-G17-03-adminx-routes-in-authz-matrix（G17-03，非阻塞）**：把 adminx 的 `/api/*`、`/api/g14/*`
   写路由登记进 `security/threat-model/authz-matrix.json`（`auth=admin`），补齐 `sourceaudit` 扫不到 adminx 的门禁缺口。
5. **前端静态托管 / 同源部署（部署注册，代码已就绪）**：admin 已内嵌静态托管（见 §7.1），
   构建 `apps/admin/dist` 后默认回退仓库内 `apps/admin/dist`，也可用 `WXLIKE_ADMIN_WEB_DIR` 显式指定；
   `/api/*` 与 SPA 同源同进程（嵌入式 server 回环监听器，无需真 proxy）。#683 起 admin 随
   `wxlike-server` 镜像部署（独立 `containers/admin/` 镜像与 compose `adminx` 服务已删除）：生产用
   `npm run build` 产出 dist、在 server 镜像构建里加入前端 build 并以 `WXLIKE_ADMIN_WEB_DIR` 指向发布目录
   （或由 nginx 托管 dist 并把 `/api` 反代到 server 进程内回环 `127.0.0.1:8090`，经隧道/堡垒机访问）；
   环境变量统一在 `deploy/production/wxlike.env.example`（参考 `docs/adminx.md` §3.2）。
   目录缺失时 admin 不 panic：`/`、`/assets/*`、SPA 回退返回 503 `ADMIN_WEB_DIR_MISSING` 并在启动日志写明路径。
6. **跨组上游端点（PARTIAL 剩余面）**：G02-05（用户/设备/群/会话）、G05-05（内容审核）、G08-04（小程序）、
   G07-07（服务目录）、G06-05/G06-03（商户/退款/提现/账本）、G02/G05/G07/G08 作业执行器；
   adminx 侧端口与冻结契约已就位，上游合入后替换 fixture 适配器即可，前端与路由不变。

---

## 5. 自检真实结果（本会话执行）

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| 后端编译 | `cargo check -p wxlike-admin`（`source $HOME/.cargo/env` 后） | **exit 0**；仅 1 条根 workspace 警告 `unused workspace dependency x25519-dalek`（根 `Cargo.toml:27`，禁改，非本 crate 错误） |
| 前端依赖 | `npm install --no-audit --no-fund`（apps/admin） | **exit 0**，added 70 packages |
| 前端类型 | `npx tsc --noEmit`（apps/admin） | **exit 0** |
| 前端构建 | `npm run build`（`tsc --noEmit && vite build`） | **exit 0**，47 modules，`dist/assets/index-*.js 217.97 kB（gzip 69.58 kB）`、CSS 8.20 kB |
| 后端编译（第 2 轮复核） | `cargo check -p wxlike-admin` | **exit 0**（仅根 `x25519-dalek` 既有警告） |
| 测试目标编译（第 2 轮） | `cargo check -p wxlike-admin --tests` | **exit 0** |
| 前端类型（第 2 轮复核） | `npx tsc --noEmit`（apps/admin） | **exit 0** |
| 静态托管 harness（第 2 轮） | `cargo test -p wxlike-admin --test g14_web_static` | **exit 0**，`3 passed; 0 failed`（真实 `App::router()` + 临时 dist） |

- 第 1 轮按任务要求**未运行**全仓 `cargo test` / `--all-targets`；G14 五组契约测试由 §4-3 的 G16 CI 步骤覆盖。
- 第 2 轮仅**定向**运行新增的 `--test g14_web_static`（单测试二进制，非全仓 `cargo test`、非 `--all-targets`）；
  其余既有测试未在本轮重跑（`cargo check --tests` 已确认全部测试目标编译通过）。
- 额外构建：`cargo build -p wxlike-admin` **exit 0**（二进制可产出、配置可解析）。
- **live 冒烟尝试与真实阻塞**：用临时空 `WXLIKE_DB` 启动 adminx 时进程 **fail-closed 退出**，日志为
  `平台库缺表 ["users","sessions","groups",...]：adminx 不建表也不改表（schema 归串行轨道），请先用同版本
  wxlike-server 打开过一次这个库`。这是部署前置（平台库需经 server 迁移），非本次代码缺陷；
  新路由 `GET /api/g14/commerce/cards` 已在 `commerce_routes()` 编译期注册，且同路由器由
  `g14_04_commerce` HTTP 测试覆盖。建议在 G00 联调环境用迁移过的平台库 + `wxlike-admin account add`
  建号后，按 §3.1 用 `npm run dev` 走一遍登录 → 五页只读 → 两阶段预览（不确认）→ 403/步进提示路径。
- 前端 `node_modules/`、`dist/` 已被 `apps/admin/.gitignore` 忽略，不进入提交。

---

## 6. 剩余具体缺口（不掩饰）

1. **跨组上游未合入**：§4-6 列出的 G02/G05/G08/G07/G06 域侧真实端点；当前 adminx 写动作在冻结契约下走本地
   fixture/投影，管理台能完整走通 HTTP 与审计，但“真实作用到用户/内容/小程序/资金”需上游落地。
2. **提现查询面缺失**：adminx 未暴露 G06 提现/资金流水只读路由（账本 owner G06）；待 G06-03 投影。
3. **商户级数据 scope**：`as_merchant` 仅 superadmin 临时口径，商户自助账号 scope 绑定未做。
4. **SSO 供应商**：无 OIDC/SAML adapter，登录页已明示 NOT_IMPLEMENTED；属 G00 身份域。
5. **前端分页覆盖**：审计、订单、申诉工单（`CasesSection`）、作业（`JobsCard`）均已接 `Pagination`，
   请求带真实 `limit/offset`、总数取 `page.total`，含加载/空/错误/上下页。**仍未分页**：隐私请求列表
   （`GET /privacy/requests` 返回 `{requests:[...]}`，后端当前无 `page` 包裹，前端按真实结构渲染、不伪造）；
   发布审核队列等若后续后端补 `page`，前端按同一模式接即可。
6. **前端工程化增强未做**：未引入 react-admin（任务允许自建骨架）、无前端单测/E2E、无 i18n（仅中文）、
   无前端 CI；`vite.config.ts` 未纳入 `tsconfig`（由 esbuild 直接加载，`tsc --noEmit` 只检查 `src`）。
7. **SPA 托管与同源部署**：adminx 已内嵌 `apps/admin/dist` 托管与 SPA fallback（§7.1）；剩余仅生产部署注册
   （镜像内 build dist、`WXLIKE_ADMIN_WEB_DIR`、可选 nginx 反代，见 §4-5）。
8. **卡券核销明细**：`g14_card_redeem` 核销流水无独立只读列表路由（卡券列表带 `state=redeemed`），
   明细查询待 G06 卡券域投影；本次有意不开放卡券发行/核销写 HTTP。

---

## 7. 第 2 轮收尾：SPA 静态托管 + 申诉/作业分页

### 7.1 adminx 托管 `apps/admin/dist`（同源，无真 proxy）

- **目录解析**（`crates/admin/src/config.rs::resolve_web_dir`，新增 `Config.web_dir: Option<PathBuf>`）：
  1. `WXLIKE_ADMIN_WEB_DIR` 显式指定——**即使目录不存在也保留 `Some`**，交给 HTTP 层显式 503，不静默回退；
  2. 编译期仓库内 `crates/admin/../../apps/admin/dist`（同仓 dev/构建部署），仅当是目录时采用；
  3. 都没有 → `None`，`/` 继续提供 D1 内置旧版内联页（`web::page`），旧行为不破坏。
- **HTTP 装配**（`crates/admin/src/http/mod.rs` + 新增 `crates/admin/src/http/web_static.rs`）：
  - `GET /` → `web_static::root`：`web_dir` 可用且 `index.html` 可读 → SPA 入口；`None` → 旧内联页；
    显式配置但目录/入口缺失 → **503 `ADMIN_WEB_DIR_MISSING`**（JSON，消息带解析路径）。
  - `GET /assets/{*path}` → `web_static::assets`：映射 `dist/assets/<rest>`，按扩展名给 Content-Type，
    拦截绝对路径与 `..`/RootDir/Prefix 穿越；文件缺失 404 `ADMIN_ASSET_NOT_FOUND`。
  - `.fallback(web_static::fallback)`：`/api` 或 `/api/*` 未命中 → **JSON 404 `ADMIN_API_NOT_FOUND`**
    （绝不回退 index.html）；其余非 `/api` 路径 → SPA `index.html`（history 深链回退）；
    `web_dir=None` 时非 api 未知路径给 JSON 404 `ADMIN_WEB_DISABLED`，不伪装成页面。
  - `/api/*` 全部走同进程既有 API 路由（同源，无需真 proxy 到别的端口）。
- **鉴权与安全头**：`auth::is_public` 新增 `/assets/` 前缀公开（登录页加载 JS/CSS 时无会话，且产物不含数据），
  精确 `/assets` 与含 `..` 形状不放行（`auth.rs` 单测钉住）；其余非 api 深链仍在 `auth::gate` 之后
  （前端用 HashRouter，浏览器不发起服务端深链；带只读静态令牌的 harness 可验证 fallback）。
  CSP（`http/health.rs`）`script-src/style-src` 增加 `'self'` 以加载同源构建产物，保留 `default-src 'none'`、
  `connect-src 'self'`、`frame-ancestors 'none'` 与旧内联所需的 `'unsafe-inline'`。
- **启动日志**：`App::build` 按解析结果 `tracing::info!/warn!` 写明前端目录路径与缺失 code；
  `Config::describe()`（`--check`）新增“前端目录”一行，不打印任何令牌。
- **缺目录行为汇总**：不 panic、不假装成功；`/`、`/assets/*`、非 api SPA 回退在显式配置缺失时均 503
  `ADMIN_WEB_DIR_MISSING`；`/api/*` 不受影响（未知 api 仍 JSON 404，未认证先被 gate 拦成 401）。

### 7.2 申诉 / 作业列表接真实分页器

- **申诉工单**（`apps/admin/src/pages/GovernancePage.tsx::CasesSection`）：新增 `offset` 状态与
  `CASE_PAGE_SIZE=20`，请求 `/api/g14/identity/cases?state=&kind=&subject_id=&limit=20&offset=`，
  总数取 `list.data.page.total`，`<Pagination>` 接上一页/下一页；筛选变更与“查询”回到第 1 页；
  保留加载 `Spinner`、错误 `ErrorBox`（带重试）、真实空态 `emptyText`。
- **作业列表**（`apps/admin/src/pages/OperationsPage.tsx::JobsCard`）：同样 `JOBS_PAGE_SIZE=20` + `offset`，
  请求 `/api/g14/jobs?kind=&state=&limit=20&offset=`，总数取 `page.total`，上下页/加载/空/错误齐备；
  重试/取消成功后 `reload()` 停留在当前页。
- **不伪造原则**：两后端端点均已支持 `limit/offset` 并返回 `{trace,page:{total,limit,offset,rows}}`
  （`g14/identity.rs::list_cases`、`g14/jobs_privacy.rs::list_jobs`，未改后端返回结构）。
  若响应缺 `page` 字段，前端显示“后端未提供该列表的分页结构”提示并保留重试，不编造行。
- **后端无分页/列表端点的情况**：本轮两个目标列表**都有**分页端点，无缺失；
  隐私请求 `GET /api/g14/privacy/requests` 当前返回 `{requests:[...]}`（无 `page`），前端按真实结构渲染、
  未强行加分页器（见 §6-5）。

### 7.3 第 2 轮自检真实结果

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| 后端编译 | `cargo check -p wxlike-admin` | **exit 0**（仅根 `x25519-dalek` 既有警告，根文件禁改） |
| 测试目标编译 | `cargo check -p wxlike-admin --tests` | **exit 0** |
| 前端类型 | `npx tsc --noEmit`（apps/admin） | **exit 0** |
| 前端构建 | `npm run build` | **exit 0**（47 modules，产出 `dist/index.html` + `dist/assets/*`） |
| 静态托管 harness | `cargo test -p wxlike-admin --test g14_web_static` | **exit 0，3 passed / 0 failed** |

`g14_web_static` 三条用例与任务验收对应（真实 `App::router()` + 临时 dist，非 mock 路由）：

1. `spa_served_deep_link_fallback_and_api_404_is_json`：`GET /` 无凭据 → 200 且 body 为 dist `index.html`
   （含 `SPA-MARKER`）；`GET /assets/app.js` 公开 → 200 原样 JS；`GET /some/spa/route` 带只读静态令牌 →
   200 回 `index.html`（SPA fallback）；`GET /api/nonexistent` 带令牌 → **404 JSON** `code=ADMIN_API_NOT_FOUND`，
   不含 index.html 标记。
2. `missing_web_dir_returns_503_with_code_and_never_panics`：显式配置不存在目录时 `GET /` 与 `/assets/x.js`
   → **503 `ADMIN_WEB_DIR_MISSING`**（消息带路径）；`/api/nope` 仍 JSON 404。
3. `no_web_dir_keeps_legacy_inline_page_at_root`：`web_dir=None` 时 `GET /` → 200 旧内联页（含“运营后台 adminx”）。

- **未跑 live 二进制整体启动**：空平台库启动 adminx 仍 fail-closed（缺 12 张平台表，adminx 不建表，见 §5），
  故三条托管验证用 handler/harness 级真实路由器完成，**未声称整体进程启动成功**。
- 未跑全仓 `cargo test` / `--all-targets`；仅定向运行上述单测试二进制。

### 7.4 第 2 轮改动文件（均在白名单内，未 commit/push）

- `crates/admin/src/config.rs`：`Config.web_dir`、`resolve_web_dir`、`describe` 行、解析单测。
- `crates/admin/src/http/web_static.rs`（新增）：`root`/`assets`/`fallback`/503/Content-Type/穿越拦截。
- `crates/admin/src/http/mod.rs`：注册模块、`App.web_dir` 字段与访问器、`/` 改 `root`、`/assets/{*path}`、`.fallback`、启动日志。
- `crates/admin/src/http/health.rs`：CSP 增加 `'self'`/`font-src 'self'`。
- `crates/admin/src/auth.rs`：`/assets/` 公开判定 + 公开面单测增补。
- `crates/admin/tests/common/mod.rs`：测试 harness `cfg` 补 `web_dir: None`。
- `crates/admin/tests/g14_web_static.rs`（新增）：静态托管/503/旧页兜底 harness。
- `apps/admin/src/pages/GovernancePage.tsx`、`apps/admin/src/pages/OperationsPage.tsx`：申诉/作业分页接线。
- `docs/plan/admin.md`：本节与 §0/§4-5/§5/§6 更新。

## 8. 第 3 轮收尾：隐私真分页 + 独立 audience + G00 挂载入口

### 8.1 隐私请求列表真分页（`GET /api/g14/privacy/requests`）

- **契约**（`crates/admin/src/g14/jobs_privacy.rs::list_privacy` + `crates/admin/src/jobs/privacy.rs::PrivacyService::list_page`）：
  - 查询参数 `limit`（缺省 **20**、上限 **100**）、`offset`（缺省 0）；
    不可解析、`limit≤0`、`limit>100`、`offset<0` 一律 **400 `PAGINATION_INVALID`**（不静默夹紧）。
  - 成功回包与其它列表一致：`{trace, page:{total, limit, offset, rows}}`；
    服务层用 `COUNT(*)` + `LIMIT/OFFSET` 下推 SQL（`user_id` 过滤与计数共用同一 WHERE），不在内存切全量。
  - **兼容字段**：同时保留顶层 `requests`（= **当前页** `page.rows`，非全量）。
    原因：前端 `apps/admin/src/pages/OperationsPage.tsx` 的 `PrivacyCard` 旧实现读 `requests.data.requests`，
    已确认存在该调用方，故不直接删字段；新前端改读 `page.rows/total`。
  - 旧的 `PrivacyService::list(user_id) -> Vec` 保留（`jobs/tests.rs` 仍在用），HTTP 路径改走 `list_page`。
- **前端**（`OperationsPage.tsx::PrivacyCard`）：`pageSize`（10/20/50，可选选择器）+ `offset` 状态，
  请求带真实 `limit/offset`，总数取 `page.total`；上一页/下一页、加载 `Spinner`、错误 `ErrorBox` 重试、
  真实空态 `emptyText`；改 `user_id` 筛选或每页条数都回第 1 页；缺 `page` 字段显示“后端未提供分页结构”提示，
  **不在前端算假总数**。表格列按后端真实字段修正为 `note` / `requested_at`（旧前端误写 `reason`/`created_at`）。

### 8.2 adminx 独立 audience（在既有 gate/鉴权内，不另起中间件）

- **配置**：`Config.audience`（默认 `admin`，`WXLIKE_ADMIN_AUDIENCE` 可覆盖）；`Config.describe()` 打印。
- **落点**：唯一凭据→身份判定 `auth::authenticate`（路由层 `auth::gate` 与 handler 参数 `AdminAuth` 共用）
  调用 `auth::require_admin_audience(audience, expected)`：
  - `Operator`（运维静态令牌）/ `AdminSession`（后台会话）→ 放行；
  - `EndUser`（`wxu_`/`usr_` 前缀的终端用户令牌）→ **401 `AUDIENCE_MISMATCH`**（本轮由旧 403 统一为 401 + 稳定码，
    消息带期望 audience 与“请用后台会话登录”）；
  - `Unknown`（认不出的串）→ 401 `Unauthorized`（missing/invalid，与“走错门”区分）。
  - 错误信封新增可选 `code` 字段（`error.rs`）：仅 `PAGINATION_INVALID` / `AUDIENCE_MISMATCH` 带码，
    其余错误保持 `{"error":"..."}` 旧信封。
- **旧路径行为保留**：`/`、`/health`、`/api/login`、隐私一次性 download、`/assets/*` 仍公开；
  静态令牌只读、后台会话写 + MFA/step-up/资源矩阵不变；`g14_01_authn_order`（8 passed）与
  `g14_01_auth_audit`（9 passed，其中终端用户用例已同步改为断言 401 + `AUDIENCE_MISMATCH`）无回归。
- **诚实边界**：adminx 不签发 JWT，凭据是不透明后台会话令牌 + 运维静态令牌，因此当前 audience 强制落在
  **凭据种类边界**（admin 凭据 vs 用户侧 `wxu_/usr_`）；`WXLIKE_ADMIN_AUDIENCE` 是声明式期望 audience，
  用于拒绝消息与 registration 描述符。真正的 JWT `aud` claim 校验需等 G00 令牌适配（见 §8.5）。

### 8.3 G00 服务端挂载入口与登记自省（不改 G00 契约文件）

- 新增 `crates/admin/src/mount.rs`（`lib.rs` 导出 `pub mod mount`）：
  - `wxlike_admin::mount::router(app: Arc<App>) -> axum::Router`：G00 可直接 `nest`/`merge` 已装配路由器；
  - `wxlike_admin::mount::registration_descriptor(audience) -> serde_json::Value`：
    `{service:"adminx", audience, version, routes:[{method,path,auth,note}...], requires:[...]}`，
    键形状对齐 `composition/registration-map.json` / `contracts/common/contract-versions.json`（**只读未改**）；
  - `GET /api/admin/registration`（`http/mod.rs` 注册，`auth::PUBLIC_PATHS` 公开，与 `/health` 同类自描述探针，
    响应不含令牌/库内容）。
- **真实返回（harness 实测，非伪造）**：
  - 未配置 `WXLIKE_ADMIN_REGISTRATION_ID` → **HTTP 200**
    `{"available":false,"reason":"G00_REGISTRATION_PENDING","service":"adminx","audience":"admin","version":"0.1.0","descriptor":{...}}`；
  - 配置非空 `WXLIKE_ADMIN_REGISTRATION_ID` → **HTTP 200**
    `{"available":true,"registration_id":"<id>","service":"adminx","audience":"admin","version":"...","descriptor":{...}}`。
  - 选 **200 + `available:false` 而非 503**：这是“尚未登记”的可解析状态，G00 应读 `descriptor/reason` 走注册流程；
    503 会被当成传输/依赖故障反复重试。端点公开但同前缀其它 `/api/admin/*` 仍在 gate 后（测试钉住无令牌 401）。
- **不伪造登记**：adminx 不探测/不写 `composition/registration-map.json` 与 `contracts/common/contract-versions.json`；
  工作树中这两个 G00 文件**没有 adminx 条目**，故当前真实状态就是 `G00_REGISTRATION_PENDING`，
  需 G00/R1/W1 按注册协议串行登记后，由运维回填 `WXLIKE_ADMIN_REGISTRATION_ID`。

### 8.4 第 3 轮自检真实结果

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| 后端编译 | `cargo check -p wxlike-admin` | **exit 0**（仅根 `x25519-dalek` 未用工作区依赖、`wxlike-platform` 未用导入两条既有 warning，均不在本 crate） |
| 测试目标编译 | `cargo check -p wxlike-admin --tests` | **exit 0** |
| 前端类型 | `npx tsc --noEmit`（apps/admin） | **exit 0** |
| 前端构建 | `npm run build` | **exit 0**（47 modules；index js 218.73 kB / gzip 69.85 kB，css 8.20 kB） |
| 静态托管回归 | `cargo test -p wxlike-admin --test g14_web_static -j 1` | **exit 0，3 passed / 0 failed** |
| lib 鉴权单测 | `cargo test -p wxlike-admin --lib auth -j 1` | **exit 0，11 passed / 0 failed**（含新增 `end_user_audience_mismatch_renders_401_with_code`） |
| 新增 handler 测试 | `cargo test -p wxlike-admin --test g14_privacy_registration -j 1` | **exit 0，4 passed / 0 failed** |
| 鉴权回归（受 401 改动影响） | `cargo test -p wxlike-admin --test g14_01_auth_audit -j 1` | **exit 0，9 passed** |
| 鉴权顺序回归 | `cargo test -p wxlike-admin --test g14_01_authn_order -j 1` | **exit 0，8 passed** |

`g14_privacy_registration` 四条用例对应：隐私分页 `page` 形状 + 兼容 `requests` + 非法分页 400 码；
终端用户令牌 401 `AUDIENCE_MISMATCH`；registration 未登记/已登记两态；自省端点公开而其它 `/api/admin/*` 仍 gated。

- 会话中途 `wxlike-identity`（他人并发未提交 WIP，`crates/features/identity/src/qr_login.rs` 等）曾短暂编译失败
  （14 个错误，非本白名单、未改动），其 owner 于 22:16 修复后 `cargo check -p wxlike-admin` 恢复 exit 0；
  本会话未修改 `crates/features/**`。
- 未跑 live 二进制整体启动（空平台库 fail-closed，见 §5）；分页/audience/registration 均以真实 `App::router()`
  的 handler/harness 级测试验证，未声称整体进程启动成功。未跑全仓 `cargo test`/`--all-targets`，定向串行 `-j 1`。

### 8.5 第 3 轮改动文件（均在白名单内，未 commit/push/reset）

- `crates/admin/src/error.rs`：`PaginationInvalid`/`AudienceMismatch` 变体、`code()` 与带 `code` 的错误信封。
- `crates/admin/src/config.rs`：`audience`、`registration_id` 字段、解析、`describe()`、单测。
- `crates/admin/src/auth.rs`：`require_admin_audience(audience, expected)` 改 401 `AUDIENCE_MISMATCH`；
  `authenticate` 接入配置 audience；`PUBLIC_PATHS` 增 `/api/admin/registration`；单测增补。
- `crates/admin/src/jobs/privacy.rs`：`PrivacyService::list_page`（COUNT + LIMIT/OFFSET）。
- `crates/admin/src/g14/jobs_privacy.rs`：`list_privacy` 严格分页校验 + `{trace,page,requests}` 兼容回包。
- `crates/admin/src/mount.rs`（新增）：`router` / `registration_descriptor` / `registration` handler。
- `crates/admin/src/lib.rs`：`pub mod mount;`。
- `crates/admin/src/http/mod.rs`：注册 `GET /api/admin/registration` 与导入。
- `crates/admin/tests/common/mod.rs`：测试 `cfg` 补 `audience`/`registration_id`。
- `crates/admin/tests/g14_privacy_registration.rs`（新增）：4 条 handler 级测试。
- `crates/admin/tests/g14_01_auth_audit.rs`：终端用户令牌断言由 403 同步为 401 + `AUDIENCE_MISMATCH`。
- `apps/admin/src/components/ui.tsx`：`Pagination` 可选每页条数选择器与“每页 N 条”。
- `apps/admin/src/pages/OperationsPage.tsx`：`PrivacyCard` 真实分页 + 真实字段渲染。
- `docs/plan/admin.md`：本节与 §0 更新。

### 8.6 仍剩什么（不掩饰）

1. **G00 实际登记**：`composition/registration-map.json` / `contracts/common/contract-versions.json` 归 G00/R1/W1，
   adminx 只暴露入口与自省；当前无 adminx 条目，`/api/admin/registration` 真实返回 `G00_REGISTRATION_PENDING`，
   需 G00 串行注册后回填 `WXLIKE_ADMIN_REGISTRATION_ID`。
2. **JWT audience claim 级校验**：adminx 现无 JWT 适配，`WXLIKE_ADMIN_AUDIENCE` 为声明式配置；
   待 G00 令牌/SSO 适配后在同一 gate 内补 `aud` claim 比对（不另起中间件）。
3. **live 进程冒烟**：空平台库启动仍 fail-closed（缺 12 张平台表，adminx 不建表），本轮以 harness 替代进程级启动。
4. 隐私列表旧 `PrivacyService::list` 仅为既有单测保留；若后续无调用方可在清理轮删除。

---

## 9. 第 4 轮收尾：登录改签平台 admin 会话 + refresh/revoke + 前端对齐

本轮在不 reset / 不覆盖 / 不 commit-push 的前提下，把 adminx 登录从"纯本地令牌"推进到"平台 admin audience 会话对"，并补齐 refresh 旋转的**诚实边界**与 revoke 吊销链。写权限仍限 `crates/admin/**`、`apps/admin/**`、`docs/plan/admin.md`；**未改 `crates/platform`、`crates/features/identity`、根 `Cargo.toml`/`Cargo.lock`**（详见 9.5）。

### 9.1 登录改签（含 TOTP step-up 之后）

`POST /api/login`（公开）在本地账号体系（口令 / TOTP / 退避 / 停用 / 角色）判定通过后：

1. 未装配平台句柄（只读测试装配、平台库打开失败）→ 回退本地会话，响应显式 `platform:false`、**不带** `access_token/refresh_token`，不伪装成平台会话；旧 dev/静态只读令牌路径保留（测试在用），但它不是平台会话。
2. 已挂平台句柄但缺 `WXLIKE_ADMIN_PLATFORM_USER_ID` → **503 `ADMIN_PLATFORM_USER_NOT_CONFIGURED`**，不伪造签发。
3. 配置齐全 → 经 `wxlike_platform::AccountSessions::issue_admin_session_pair(user_id, ttl_ms, Some(SessionDevice{device_name:UA, ip}))` 签发 `audience="admin"` 会话对；平台写 `sessions.audience='admin'` 与 `identity_refresh.audience='admin'`（测试用摘要断言两表）。
4. 用平台 `access_token` 桥接一条本地会话行（`accounts.bind_platform_session` 存 access/refresh 摘要、`sid`、`platform_user_id`），门内既有 `accounts.session()` 即可识别 Bearer；同时删掉第 1 步的临时本地令牌行，避免两枚有效会话。

成功响应体：

```json
{
  "token": "<access_token，兼容旧前端>",
  "session": { "...": "本地桥接会话（含 sid/platform 字段）" },
  "platform": true,
  "access_token": "...",
  "refresh_token": "...",
  "expires_at": 1730000000000,
  "audience": "admin",
  "sid": "..."
}
```

新增配置 `WXLIKE_ADMIN_PLATFORM_USER_ID`（平台 `users.id`，登录签发归属；要求该用户在同版本平台库为活跃用户，否则平台返回 `NotFound` → 映射为上述 503）。生产装配在 `http/mod.rs::App::open`  best-effort `Platform::open(Some(cfg.platform_db))` 后 `attach_session_issuer`，打开失败仅 warn，不拖垮只读面。

### 9.2 refresh 端点：真实旋转 / 一次性 / 重放吊销 / audience 隔离

`POST /api/admin/auth/refresh`（**公开**，body `{"refresh_token":"..."}`；在 `auth::PUBLIC_PATHS` 精确放行，revoke 不放行）。成功回 `200 {"access_token","refresh_token","expires_at","audience":"admin","sid","token"}`（与 login 同形状，`token` 为 access 兼容别名）。判定顺序：

| 情况 | HTTP | 稳定码 | 是否消费 refresh |
| --- | --- | --- | --- |
| 空 / 未知摘要 / 已过期 / 已撤销 | 401 | `REFRESH_INVALID` | 否 |
| user 链 refresh 打到 adminx | 401 | `AUDIENCE_MISMATCH` | **否（只读预读，不旋转）** |
| admin 链重放（旧 refresh 二次使用 / 并发抢用失败） | 401 | `REFRESH_REPLAYED` | 是，平台事务内吊销整条 sid 链，adminx 同步本地吊销 |
| 平台会话服务不可用（未装配句柄 / 平台库故障） | 503 | `ADMIN_REFRESH_UNAVAILABLE` | 否 |
| 合法未用的 admin refresh | **200** | — | 一次性消费，签发同 audience / 同 sid 新对 |

**真实旋转**：`platform_sessions.rs::AdminSessionIssuer::rotate` 调平台 `AccountSessions::rotate_session_refresh_scoped(token, "admin")`；平台侧一次性条件更新（`used_at IS NULL`），成功后新 access/refresh **保持 admin audience 与同一 sid**（admin 链出新 admin access，不降级成 user）。adminx 成功后用新 access/refresh 经 `bind_platform_session` 覆盖同一 sid 的本地桥接行（先 `delete_sessions_by_sid` 再 bind），门内即可识别新 Bearer。

**一次性消费与重放吊销如何落 SQL**：

- 链只读预读：`SELECT audience,sid,user_id,used_at,revoked_at,expires_at FROM identity_refresh WHERE token_hash=?1`，参数为 `wxlike_platform::token_digest(raw_refresh)`（sha256_hex，与平台/身份域同一摘要）；查无此行 / 查询出错一律 `Ok(None)`（认证面 fail closed）。该预读只用于区分 audience（平台 scoped 方法把 audience 不符与无效都归为 `Unauthorized`），不消费。
- 一次性消费由平台旋转引擎的条件 `UPDATE ... WHERE used_at IS NULL` 保证；并发同一 refresh 只有一个成功，输家按重放处理。
- 重放时平台在**同一事务**内吊销整条 sid 链：`identity_refresh.revoked_at` 置位 + `DELETE FROM sessions WHERE user_id=? AND sid=?`（等价平台 repo `revoke_by_sid`），同 sid access 立即失效；平台回 `PlatformError::RefreshReplayed{sid}`。
- adminx handler 收到 `RefreshReplayed{sid}` 后同步本地：`session_by_sid` 找到桥接行 → `delete_sessions_by_sid` 删本地 access 桥接、best-effort 再调 `revoke_sid_chain` 兜底平台 access、`record_revoked_sid(sid,"system:refresh-replay")` 写幂等台账；随后回 401 `REFRESH_REPLAYED`。

**audience 隔离落点**：handler 先只读预读链 `audience`，`!= "admin"` 在任何写操作前返回 401 `AUDIENCE_MISMATCH`（user 链不被消费，测试断言其仍可在平台 user 链旋转）；平台 `rotate_session_refresh_scoped` 内部也按真实 audience 校验，不一致回 `Unauthorized` 且不消费。反向 user 面 `/api/auth/refresh` 仍只接受 user 链。adminx 门内 access 鉴权沿用第 3 轮 `WXLIKE_ADMIN_AUDIENCE`（默认 admin）gate。

### 9.3 revoke 端点：幂等 / 404 / 403

`POST /api/admin/auth/revoke`（**门后**，body `{"sid":"..."}`；静态 Operator 只读令牌经 `incoming.writer()?` 直接 403）：

- **无 sid（吊销当前会话）**：删本地令牌行 → 若当前桥接会话带 `sid`+`platform_user_id`，平台侧 `revoke_sid_chain`（refresh 链 + access 行同事务）→ `delete_sessions_by_sid` → 写幂等台账；回 `200 {"revoked":true,"scope":"current"}`。
- **显式 sid**：
  - 台账 `admin_revoked_sids` 已命中 → `200 {"revoked":true,"idempotent":true,"sid":...}`（重复吊销幂等，不回 404）；
  - 本地 `session_by_sid` 查无 → **404**（不泄露存在性之外的信息）；
  - 调用者非 superadmin 且目标 `account_id != caller.account_id` → **403 `REVOKE_FORBIDDEN`**；
  - 授权通过 → 删本地桥接行 + 平台链吊销 + 写台账，回 `200 {"revoked":true,"sid":...}`。
- 台账表 `admin_revoked_sids(sid PRIMARY KEY, revoked_at, by_account)`，`INSERT OR IGNORE` 保证幂等；`was_revoked_sid` 先于 404 判定，使"吊销后再查"稳定回 200。

> 事务边界：平台库的 refresh+access 吊销在**平台库单连接事务**内原子完成；adminx 本地台账/桥接行在独立的 `adminx.db`，不与平台库跨库事务，平台侧失败按 best-effort 不阻断本地吊销（与"本地先登出"的降级策略一致）。

### 9.4 前端会话存储与续期对齐

- 新增 `apps/admin/src/auth/tokens.ts`：集中 5 个 localStorage 键（access `wxlike_admin_session_token`、refresh、sid、expires_at、audience）与 get/set/clear；`refreshAccessToken()` 用**原生 fetch**（避免与 `api/client.ts` 循环依赖）+ 模块级 `inflight` 单飞，并发 401 只发一次 refresh；成功覆盖落盘新 access/refresh/expires/audience/sid，失败（401 无效/重放/audience 不符，或 503 平台不可用）清会话返回 `null`，不返回假 token。
- `apps/admin/src/api/client.ts`（唯一 HTTP 出口）：401 且非认证端点、未重试过、本地有 token 时 → 单飞续期一次并以 `_retried:true` 重试原请求（**`_retried` 防无限循环**）；续期失败 → `clearSessionTokens()` + `redirectToLogin()`（置 `#/login`）+ 抛 401；`/api/login`、`/api/logout`、`/api/admin/auth/refresh`、`/api/admin/auth/revoke`、`/api/admin/registration` 不触发自动续期；错误体解析稳定 `code`。
- `apps/admin/src/auth/session.tsx`：登录成功落盘 access（`reply.access_token ?? reply.token`）/refresh/sid/expires/audience；登出先 `POST /api/admin/auth/revoke`，失败再兜底 `POST /api/logout`，最后 `clearSessionTokens()`；启动 `/api/me` 失败清空全部会话字段。
- `apps/admin/src/api/types.ts`：`LoginReply` 扩展平台字段，新增 `RefreshReply` / `RevokeReply`。

### 9.5 平台依赖与 Cargo.lock（净改动为零）

- 本轮**最终未新增任何直接依赖**：复用既有 `wxlike-platform`（`AccountSessions` / `Platform` / `SessionDevice` / `SessionPair` / `token_digest`）与 admin 已有的 `rusqlite`。admin refresh 旋转走平台门面 `AccountSessions::rotate_session_refresh_scoped(token,"admin")`；链只读预读与重放兜底吊销经 `Platform::db()` 公开句柄执行最小 SQL（读等价身份域 `refresh::find_with`，吊销等价 `refresh::revoke_sid_with` + 平台 repo `revoke_by_sid`），**未改 `crates/platform`、`crates/features/identity` 源码**（平台侧 scoped 方法由平台另一代理补齐，本会话只消费）。
- 过程中曾临时给 `crates/admin/Cargo.toml` 加 `wxlike-identity` 直接依赖以复用其引擎；为不触碰白名单外的根 `Cargo.lock`，随后改为上述 `Platform::db()`+rusqlite 方案并移除该依赖。最终 `git diff -- crates/admin/Cargo.toml` 为空；`Cargo.lock` 中 `wxlike-admin` 块无 `wxlike-identity` 新增行，本轮对 `Cargo.lock` 净贡献为 0（lock 内其余 `wxlike-content/favorites/features-calls/features-messaging` 等 hunk 为并发 agent 的未提交改动，本会话未回退、未覆盖）。

### 9.6 第 5 轮自检真实结果（refresh 真实接线）

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| 后端编译 | `cargo check -p wxlike-admin` | **exit 0**（仅根 `x25519-dalek` 未用工作区依赖、`wxlike-platform` `issue_refresh` dead_code 两条既有 warning，admin crate 无新增 warning） |
| 测试目标编译 | `cargo check -p wxlike-admin --tests` | **exit 0** |
| 全包串行回归 | `cargo test -p wxlike-admin -j 1` | **exit 0**；lib **153 passed**，各集成二进制全绿（合计 **256 passed**，含 `g14_admin_auth_sessions` **8 passed**；另有 1 个 ignored 属既有其他二进制，非本轮用例） |
| 新增会话用例 | `cargo test -p wxlike-admin --test g14_admin_auth_sessions -j 1` | **exit 0，8 passed / 0 failed / 0 ignored** |
| 前端类型 | `npx tsc --noEmit`（apps/admin） | **exit 0** |
| 前端构建 | `npm run build` | **exit 0**（48 modules；index js 220.52 kB / gzip 70.44 kB，css 8.20 kB） |

`g14_admin_auth_sessions` 8 用例：①登录签发真实 admin 对且 access 过 gate、平台两表 audience=admin；②无 issuer 回退本地（`platform:false`、无 access_token）；③user 链 refresh → 401 `AUDIENCE_MISMATCH`，且只读预读不消费（该 user refresh 随后仍可在平台 user 链旋转成功）；④未知/空 refresh → 401 `REFRESH_INVALID`；⑤**admin refresh 真实旋转成功**：200、`audience=admin`、**sid 不变**、新 access/refresh 均与旧不同、`expires_at>0`，新 access 过 `/api/me`、旧 access 因本地桥接被替换而 401；⑥**重放**：先成功旋转拿新对，旧 refresh 二次使用 → 401 `REFRESH_REPLAYED`，新/旧 access 均 `/api/me` 401，平台 `identity_refresh.revoked_at` 置位且 adminx `admin_revoked_sids` 有台账；⑦revoke 的 403/404/superadmin 200/重复幂等/owner 自吊销/空 body/静态令牌 403；⑧**并发** 8 个请求抢同一 refresh，恰 1 个 200、其余全 401（`REFRESH_INVALID`/`REFRESH_REPLAYED`）、无 5xx。

> 本轮共享 `target/debug` 构建锁在开始前已由用户清空（一个停滞的 server 构建进程），全程 `-j 1` 串行未再排队；未 kill 任何他人进程，未跑全仓 `--all-targets`。

### 9.7 改动文件（均在白名单内，未 commit/push/reset）

**第 5 轮增量（refresh 真实接线）**：

- `crates/admin/src/error.rs`：`RefreshReplayed` 由单元变体改为 `RefreshReplayed(String)`（携带平台 sid 供本地同步，不直接回客户端）；删除 `AdminRefreshNotWired`，新增 `RefreshUnavailable(String)`（503 `ADMIN_REFRESH_UNAVAILABLE`），`parts()/code()` 同步。
- `crates/admin/src/platform_sessions.rs`：`AdminSessionIssuer` 新增 `rotate(refresh_token)`，`Platform` 实现调 `rotate_session_refresh_scoped(token,"admin")`，错误分类 `RefreshReplayed{sid}`/`Unauthorized`/其余 503；模块文档改为真实 scoped 旋转契约。
- `crates/admin/src/http/session.rs`：重写 `refresh` handler——只读预读区分 audience → 真实 `rotate` → 成功同 sid 重建本地桥接并回同形状 JSON；`RefreshReplayed` 分支同步删本地桥接 + best-effort 平台兜底吊销 + 写 `admin_revoked_sids` 台账；不再返回 501。
- `apps/admin/src/auth/tokens.ts`、`apps/admin/src/api/client.ts`：仅更新过时 501 注释为真实错误码语义；单飞/失败清场/`_retried` 防循环逻辑不变。
- `crates/admin/tests/g14_admin_auth_sessions.rs`：501 用例替换为成功旋转（同 sid、新 refresh/access、旧 access 失效）；重放用例改为先旋转再重放并断言同 sid access 失效 + 平台/本地双吊销；user 用例补"不消费"断言；新增 8 并发唯一成功用例（共 8 用例，0 ignore）。
- `docs/plan/admin.md`：§0、§9.2、§9.4、§9.5、§9.6、§9.7、§9.8 更新为真实端点与错误码。

**第 4 轮基线**：

后端：

- `crates/admin/src/error.rs`：第 4 轮引入 `RefreshInvalid`/`RefreshReplayed`/`AdminRefreshNotWired`/`RevokeForbidden`/`PlatformUserMissing` 变体、`parts()` 状态码与 `code()` 稳定码（`AdminRefreshNotWired` 第 5 轮已删除，`RefreshReplayed` 改为带 sid，见上）。
- `crates/admin/src/config.rs`：`platform_admin_user_id`（`WXLIKE_ADMIN_PLATFORM_USER_ID`）解析/describe。
- `crates/admin/src/platform_sessions.rs`（新增）：`AdminSessionIssuer` trait + `Platform` 实现（签发、refresh 链只读、单事务 `revoke_sid_chain`）。
- `crates/admin/src/lib.rs`：`pub mod platform_sessions;`，补全 doc 示例 Config 字面量。
- `crates/admin/src/accounts/mod.rs`：`Session` 增 `sid/platform_user_id/platform`；`admin_sessions` 建表增列与 `idx_as_sid`；`admin_revoked_sids` 台账；`migrate_session_columns` 幂等迁移。
- `crates/admin/src/accounts/session.rs`：`session()` 扩展三列与过期删除修正；`session_by_sid`、`bind_platform_session`、`delete_sessions_by_sid`、`record_revoked_sid`、`was_revoked_sid`。
- `crates/admin/src/http/mod.rs`：`OnceLock<Arc<dyn AdminSessionIssuer>>`、生产 `Platform::open`+`attach_session_issuer`、`attach/accessor`、注册 refresh/revoke 两条路由。
- `crates/admin/src/http/session.rs`：login 改签 + `refresh`/`revoke` handler 与 `LoginReply` 平台/本地两构造。
- `crates/admin/src/auth.rs`：`PUBLIC_PATHS` 精确放行 `/api/admin/auth/refresh`（revoke 不放行），单测清单同步。
- `crates/admin/tests/common/mod.rs`：测试 `cfg` 补 `platform_admin_user_id:None`。
- `crates/admin/tests/g14_admin_auth_sessions.rs`（新增）：7 条真实 router + 真平台库用例。

前端：

- `apps/admin/src/auth/tokens.ts`（新增）：会话字段存储 + 单飞 refresh + 跳登录。
- `apps/admin/src/api/client.ts`：401 单飞续期一次重试、`_retried` 防循环、认证端点排除、错误 `code` 解析。
- `apps/admin/src/api/types.ts`：`LoginReply` 平台字段 + `RefreshReply`/`RevokeReply`。
- `apps/admin/src/auth/session.tsx`：登录落盘、登出 revoke、启动清场。

文档：`docs/plan/admin.md`（本节 + §0 第 4 轮要点）。

### 9.8 仍剩什么（不掩饰）

1. **admin refresh 已真实接线（第 5 轮）**：`POST /api/admin/auth/refresh` 经 `rotate_session_refresh_scoped(token,"admin")` 一次性旋转、同 audience/同 sid 续链；重放由平台事务吊销整链并由 adminx 同步本地桥接/台账。剩余可加强项：refresh 绝对 TTL / 设备指纹绑定、旋转后旧 access 桥接行的并发删除与重建竞态（当前靠 adminx 单连接 Mutex 串行，跨库非事务，见第 3 点）。
2. **生产登录前置**：`WXLIKE_ADMIN_PLATFORM_USER_ID` 必须指向同版本平台库中活跃的平台用户，否则登录 503；该平台用户与 adminx 本地账号是两套表，需部署时对齐归属。
3. **跨库吊销非事务**：平台库 refresh+access 吊销在单事务内；adminx 本地桥接行/台账在 `adminx.db`，跨库不参与同一事务，平台侧失败为 best-effort（本地仍登出）。
4. 沿用 §8.6：G00 实际登记与 `WXLIKE_ADMIN_REGISTRATION_ID` 回填归 G00/R1/W1；JWT `aud` claim 级校验待 G00 令牌/SSO 适配；live 进程整体启动在空平台库仍 fail-closed（本轮以真实 `App::router()` harness 验证，未声称进程启动成功）。
