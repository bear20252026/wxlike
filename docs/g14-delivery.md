# G14 交付说明：管理后台与运营闭环

分支 `feat/FP-G14`（base `f3c1a2c`）｜组跟踪 #95｜任务 #176 #178 #180 #182 #185

本文件是 G14 五张卡的交付底稿：做了什么、怎么验证的、哪些还没结项。**只改
`crates/admin/**`**；凡超出 G14 独占写路径的东西都登记在
`integration-requests/G14/G14-0X.yaml`，由 G00 执行。

---

## 1. 结论速览

| 卡 | 范围 | 代码 | 用例 | 未结项（阻塞 ACCEPTED） |
|---|---|---|---|---|
| G14-01 | 管理身份、RBAC、审计骨架 | `auth.rs` `audit.rs` `store.rs` `migrations/0001` | `tests/g14_01_auth_audit.rs`（8）+ 单测 17 | G00-02 网关层 audience；G00-03 迁移编号 |
| G14-02 | 用户/设备/群/申诉 | `identity.rs` | `tests/g14_02_identity.rs`（7）+ 单测 10 | G02-09 四个身份管理端点（真实域） |
| G14-03 | 内容/小程序/服务审核 | `publishing.rs` | `tests/g14_03_publishing.rs`（9）+ 单测 9 | G05-05 / G08-01 / G07-04 端点 |
| G14-04 | 商户/卡券/资金/对账 | `commerce.rs` | `tests/g14_04_commerce.rs`（7）+ 单测 11 | G06-03 退款出账与对账口径 |
| G14-05 | 作业/隐私/可观测 | `jobs.rs` | `tests/g14_05_jobs.rs`（5）+ 单测 14 | 域侧作业回报通道 |

**为什么还不能标 ACCEPTED**：五张卡的权限、审计、幂等、脱敏属于 G14 的真实实现；
域侧效果（封号、审核/发布、commerce 退款/出账）由生产装配直调 G02/G05/G06/G07/G08
真实域或 `wxlike-publishing` / `wxlike-commerce` 域 API，不再使用 fixture 端口。
剩余上游契约端点按 §7 未结项清单跟踪。

> **目标错位已纠正（第四轮审计 N2，2026-11-17）**：本文件早先版本把上游端点派给了
> 范围不匹配的责任卡——身份管理端点误派 G02-05（设置/账户数据生命周期）、签包发布
> 误派 G07-07（购物/游戏路由）、退款出账误派 G09（通话/音视频）。现已改派：
> 身份管理端点 → **G02-09**（账户治理与管理端点，新增卡；G02-08 编号被 draft PR #364
> 占用故顺延）、签包发布 → **G08-01**（包供应链）、服务目录可见性 → **G07-04**
> （服务目录，原误派 G08-04 小程序目录）、退款出账与对账 → **G06-03**（账本域）。
> 照旧清单去催 G02-05/G07-07/G09 会催错人，请以本表与 integration-requests/G14 为准。

---

## 2. 架构与三条边界

```
运维浏览器/隧道 ──HTTP(仅回环)──> wxlike-server 进程内 admin 监听器 127.0.0.1:8090
                                     ├── 共享 PlatformState（平台库/连接与内存态）
                                     └── PG `admin` schema（账号 / 会话 / 审计等本地表，复用共享 PgPool）；
                                        业务事实在 `publishing` / `commerce` 域 schema/表
                                     └── 写操作经共享平台句柄进程内直调公开领域 API
                                         （AdminOpsDesk / ReportDesk / ModerationDesk / G14 端口）
公网 router 0.0.0.0:8099 不含 admin 路由、不挂载任何 `/api/admin/*` 管理路由；8090 不发布到主机/公网（#683 R1 起）。
```

1. **不写平台 public schema**。G14 只在独立 PG `admin` schema 里维护账号/会话/审计等本地表
   （旧 `g14_*` 平行表已由根迁移 0006 前向退役），平台库仍以只读方式打开。所有会改线上
   状态的动作直调真实域 API（`wxlike-identity` / `wxlike-publishing` / `wxlike-commerce`），
   由域内状态机落库并投影到运行时读面——绕过域改库会留下"后台改了、服务没改"。
2. **不复制别组规则**。谁能做什么在 `auth` 的矩阵里；业务状态机（工单、审核项、
   发行、作业）在本组；资金与内容真值在域侧。跨组需要的东西用契约 fixture 交接。
3. **写操作可追责**。静态运营令牌只能读；写必须后台会话；敏感动作还要当场验过
   动态码（step-up，15 分钟窗口）。`g14_audit` 由 SQLite 触发器拒绝
   `UPDATE/DELETE`。admin 的 `g14_journal` 第 3 套账本已停用（SQLite 迁移 0005、
   PG 根迁移 0004 删除），人工补账统一走 `wxlike-ledger` 公开账本。

**部署接线（2026-11-21 初版，2026-12-22 #683 收口）**：初版曾用独立
`containers/admin/Dockerfile` 构建 `wxlike-admin` 并在 compose 定义 `adminx` 服务；
**#683 PR2 已删除该独立镜像/服务**，admin 现嵌入 `wxlike-server` 进程（PR1 #702）：
`WXLIKE_ADMIN_HTTP`（默认 `127.0.0.1:8090`，强制回环、不并入公网 router）由 server
组合根单独监听，复用共享 `PlatformState` 与唯一 `PgPool`；
`WXLIKE_ADMIN_TOKEN`、`WXLIKE_ADMIN_PLATFORM_TOKEN` 归并到 server 服务与
`deploy/production/wxlike.env.example`，compose 不发布 8090。admin PG schema 见
`migrations/0002_admin_native.sql`。公网 `/api/admin/*` 管理路由已在 #683 R1 全部移除；
`WXLIKE_ADMIN_PLATFORM_TOKEN` 在身份治理/隐私进程内直调（`AdminOpsDesk`）时必须是 identity
域签发的 **Admin audience 会话令牌**（PR #453），静态 `WXLIKE_ADMIN_TOKEN` 会被拒成 401。
旧 `WXLIKE_ADMIN_BIND` 仅保留兼容解析且同样强制回环。

模块与路由：

| 模块 | 职责 | 路由前缀 |
|---|---|---|
| `auth.rs` | audience、资源×动作矩阵、step-up 窗口 | `/api/g14/auth/matrix`、`/api/g14/session/stepup` |
| `audit.rs` | append-only 审计 + 哈希链校验 + 脱敏 | `/api/g14/audit`、`/api/g14/audit/verify` |
| `identity.rs` | 工单状态机、两阶段危险动作、元数据投影 | `/api/g14/identity/*` |
| `publishing.rs` | 审核队列、规则版本、签包/发布/撤回、服务卡片 | `/api/g14/publishing/*` |
| `commerce.rs` | 商户隔离、退款双人、分录、对账差异、导出 | `/api/g14/commerce/*` |
| `jobs.rs` | 作业重试/取消、批量回执、隐私请求、健康面、限流 | `/api/g14/jobs`、`/privacy/*`、`/health/summary` |

---

## 3. 每卡实现要点与验收证据

### G14-01 管理身份、RBAC 与审计骨架

- **独立 audience**：`auth::Audience` 分 `operator`（静态令牌，只读）/ `admin_session`
  / `end_user`（`wxu_*`，一律 403 并说明走错门）/ `unknown`（401）。
- **资源级权限**：`Resource`（16 类）× `Action`（read/write/destructive/export_pii/
  sign_package/approve_money），角色 `viewer/moderator/publisher/finance/superadmin`。
  新岗位在老 `rbac::OPS` 目录里**只有读**，防止"给财务 Write 顺手给了工单处置权"。
- **step-up**：`Destructive / ExportPii / SignPackage / ApproveMoney` 四类动作除角色外
  还要 15 分钟内的验码窗口；过期消息带"多久前验的、怎么续"。
- **审计**：每行 `actor / role / action / object / reason / before_digest / after_digest /
  trace / outcome / detail(脱敏) / prev_hash / hash`；`verify()` 从头重算，改一行即断链。
- 证据：`crates/admin/tests/g14_01_auth_audit.rs`
  （audience、静态令牌只读、只读岗越权留痕、step-up 三段、前后摘要与脱敏、
  链校验与过滤、参数错误 422、上游超时 502 + failed 审计、健康面不泄漏）。

### G14-02 用户、设备、群与申诉管理

- 域侧动作经 `PlatformPort`：`suspend/unsuspend/revoke_device/govern_group`，
  回执 `sessions_revoked` 就是"封禁即时撤销会话"的验收数值。
- 危险动作两阶段：`dry_run` 出预览（一次性令牌，5 分钟，指纹绑对象+动作+理由+时长）→
  带 `confirm` 执行；重放/换对象/换理由/过期各有明确拒绝理由。
- 工单状态机 `open → triaged → actioned|rejected → closed`，禁跳步，每步必带理由。
- E2EE 边界：`project()` 白名单投影，只出元数据，返回 `dropped_fields` 计数。
- 证据：`tests/g14_02_identity.rs`（封禁踢会话 + 解封留痕、令牌单次、工单全流程、
  无明文、设备/群动词送达、非法动词前置拒绝、批量逐条回执 + 逐条审计）。

### G14-03 内容、小程序与服务发布审核

- 审核（moderator）与签包（publisher）**两个动作**：`sign_package` 只有 publisher 有，
  且要 step-up；发布要求已签名；撤回按 Destructive 归 superadmin。
- 下架/恢复先打域侧再改库：域侧失败则库里状态不变（避免"库里下架、线上还在"）。
- 幂等：提交按 `idem`；发布按状态机，失败停在 `signed`，重试不产生新版本。
- 配置只存引用：`key_ref` 必须以 `vault://` 开头，明文密钥在入口 422；回执只回
  `secret_configured` 布尔；每次成功写入 `version + 1`。
- 证据：`tests/g14_03_publishing.rs`（空队列 + 规则版本、idem、下架/恢复驱动域侧、
  权限分离、发布失败可重试、明文密钥拒绝 + 版本递增、只读岗不能判定）。

### G14-04 商户、卡券、资金与对账台

- **没有余额列**：`no_balance_column_exists_anywhere` 用 `PRAGMA table_info` 断言
  `g14_merchant/order/card/journal` 都没有 `balance`；人工补账只能写借贷分录且必须平。
- 退款：同 `idem` 一张单；≥ ¥5000 要两个**不同**审批人（同一人第二次被拒）；
  已批准再批准幂等、不重复打款。
- 商户隔离：`MerchantScope::Only` 在 SQL 层过滤，越权单查返回 `None`（不给 403 免探测）。
  HTTP 面 `?as_merchant=` 仅 superadmin 可用（商户自助账号的绑定见 REQ-G0X）。
- 导出：要求 `ExportPii` + step-up；CSV 对 `= + - @` 开头单元格加 `'`（公式注入）。
- 证据：`tests/g14_04_commerce.rs` 7 例（隔离、双人审批、小额单人、分录平衡与重放、
  差异收敛、导出防护、idem 与额度上限）。

### G14-05 运营作业、隐私请求与可观测入口

- 作业：`queued/running/succeeded/failed/cancelled`；只有 failed/cancelled 可重试，
  重试**恢复原作业**（同一行，`attempts+1`），连点幂等；取消是终态。
- 批量处置：逐条命令、逐条审计、逐条回执；取消标记在每项之前读库，所以能落在中间，
  回执 `processed + skipped == total`。
- 隐私请求：令牌只回一次，库中只存 sha256；24h 过期；错令牌 403；无令牌 422；
  `fulfill` 用受影响行数判定，重复交付被拒。
- 可观测：只给计数 + 审计链状态 + uptime，`withheld` 字段明写"配置/连接串/密钥/令牌/内容不可见"。
- 限流：令牌桶（60 容量 / 2 QPS per actor），429 带"约 N 秒后可重试"。
- 证据：`tests/g14_05_jobs.rs` 5 例 + `jobs` 单测 14 条（含中途取消、逐项失败不吞、限流）。

---

## 4. 迁移与回滚

- 迁移：`crates/admin/migrations/0001_g14_ops.sql`（内嵌进二进制，`include_str!`）。
  只 `CREATE TABLE/INDEX/TRIGGER`，**不 `ALTER` 任何既有表**，与 D1/D2/D3 的
  `admin_accounts / admin_sessions / admin_oplog` 完全正交。
- 版本闸门：先读 `PRAGMA user_version` 再决定迁移；**更大的版本直接拒启动**
  （拒绝在更新结构上按旧代码写数据），单测 `newer_schema_is_refused_instead_of_guessed`。
- 回滚：`0001_g14_ops.down.sql` 先删触发器再删表，最后 `user_version = 0`；
  单测 `rollback_removes_only_its_own_tables` 验证"只删自己、既有表还在、可再次升级"。
- 生产回滚步骤（写进 PR 说明）：① 停 `wxlike-server`（嵌入式 admin 随进程停写；单写者，
  WAL 下换 schema 会与在途事务冲突）
  ② 对 PG `admin` schema 做逻辑备份归档（含审计链，删表即销毁证据）
  ③ 跑 down 脚本 ④ 回退二进制。

---

## 5. 最小权限与日志脱敏证据

| 面 | 做法 | 用例 |
|---|---|---|
| 审计脱敏 | `message/content/body/plaintext/ciphertext/secret/token/password/phone/...` 整值 → `[redacted]`；`*_ref/_digest/_id/_at` 等引用类不脱敏 | `audit::tests::sensitive_values_never_reach_storage`、`digests_are_stable_and_ignore_injected_plaintext` |
| 用户视图 | 白名单投影，只出元数据 + `dropped_fields` | `identity::tests::projection_drops_every_content_field`、`g14_02::admin_never_sees_message_plaintext` |
| 密钥 | 只存 `vault://` 引用，明文入口 422；回执只回布尔 | `publishing::tests::service_config_never_accepts_or_returns_plaintext_secrets` |
| 健康面 | 只有计数 / 链状态 / uptime，`withheld` 明写不可见项 | `jobs::tests::health_summary_exposes_counts_and_never_secrets`、`g14_01::health_summary_never_leaks_secrets` |
| 隐私令牌 | 库中只存哈希，明文只回一次，24h 过期 | `g14_05::privacy_export_token_is_the_only_way_to_fetch` |
| 付款资料 | `mask_payout` 只留后四位 | `commerce::tests::payout_details_are_masked` |

---

## 6. 怎么跑

```bash
# 单元 + 集成（G14 全部验收面）
cargo test -p wxlike-admin --lib
cargo test -p wxlike-admin --test g14_01_auth_audit
cargo test -p wxlike-admin --test g14_02_identity
cargo test -p wxlike-admin --test g14_03_publishing
cargo test -p wxlike-admin --test g14_04_commerce
cargo test -p wxlike-admin --test g14_05_jobs
# 既有 D1/D2/D3 不能被改坏
cargo test -p wxlike-admin --test d1_read_only --test d2_audit_reports --test d3_rbac_mfa
```

CLI 侧不需要新的环境变量：`WXLIKE_ADMIN_TOKEN` / `WXLIKE_PLATFORM_URL`
沿用 D1/D2/D3 的那一套。新增角色可用
`wxlike-admin account add --name fin --role finance`。

---

## 7. 未结项清单（ACCEPTED 前必须清）

1. **真实域端点**：`integration-requests/G14/G14-02.yaml` 的 REQ-G02-09 四个身份端点、
   `G14-03.yaml` 的 G05-05 内容 / G08-01 签包 / G07-04 服务目录端点、
   `G14-04.yaml` 的 G06-03 出账端点（目标错位已按第四轮审计 N2 纠正，见 §1）。
   生产 `G14::with_direct` 已直调真实域；`/api/miniapps`、`/api/services` 运行时读面已
   直接投影 `publishing` 域。
2. **G00-02 网关 audience**：嵌入式 admin 仅监听回环 `127.0.0.1:8090`、不并入公网 router，
   不应直接对公网暴露；若经反代/网关暴露，网关层要拒用户令牌（只放行 Admin audience）。
3. **G00-03 迁移编号**：给 `0001_g14_ops` 登记串行编号。
4. **G00-03 契约命名**：本卡引入的 action 词表（`admin.login` / `operator.role` /
   `audit.query` / `admin.user.suspend` / `device.revoke` / `review.case` /
   `admin.content.review` / `mini.publish|revoke` / `service.configure` /
   `admin.merchant.manage` / `reconcile.review` / `refund.approve` /
   `admin.job.list|retry|cancel` / `privacy.export|delete` / `health.summary`）
   需在契约冻结时批准或改名。**注意**：G14 是后台，不属于 331 条 UI 入口账，
   因此没有 entry_id；跨组引用用 action 词表 + 任务号。
5. **apps/admin 前端**：本 PR 未提交前端页面。原因不是省事：任务单自己写着
   "目标路径须经 G00 纯拆分后创建"，而 `apps/` 下目前只有 `mobile/`，`apps/admin`
   还不存在——在别人的目录里先落地会破坏 G00 的路径裁决。当前 `/api/g14/*` 的响应
   形状就是前端契约（§2 的模块表 + 用例里的实际断言），目录一经 G00 划出即可按
   react-admin（MIT）壳接上，不需要改后端。
6. **撤回权限归属**：小程序撤回目前按 Destructive 归 superadmin。若业务要求发布岗
   自行撤回，需要改矩阵 + 补用例（写在这里而不是偷偷放宽）。

---

## 8. PR 交接清单

- 改动路径：`crates/admin/src/{auth,audit,store,identity,publishing,commerce,jobs,g14}.rs`、
  `crates/admin/src/{lib,http,error,rbac,accounts}.rs`（仅接线与新增角色/方法）、
  `crates/admin/migrations/0001_g14_ops.{sql,down.sql}`、
  `crates/admin/tests/g14_common/mod.rs`、`crates/admin/tests/g14_0{1..5}_*.rs`、
  `integration-requests/G14/G14-0{1..5}.yaml`、本文件。
- 契约版本：`admin-g14-v1`。
- 测试命令与结果（本地实跑）：
  `--lib` **116 passed**（G14 新增单测 61 条）；
  `g14_01` 8 / `g14_02` 7 / `g14_03` 7 / `g14_04` 7 / `g14_05` 5 = **34 条集成用例全绿**；
  既有 `d1_read_only` 11 / `d2_audit_reports` 8 / `d3_rbac_mfa` 14 全绿（无回归）；
  `cargo fmt -p wxlike-admin --check` 干净，编译零 warning。
- 已知代价：`sha2`/`hex`/`async-trait` 加入 `crates/admin` 依赖，但都是
  workspace 已有条目，未新增第三方代码版本。

## 2026-10-25 合并整改

在 main `936b411fb3fdb72133fbdb28749991c1f0ef0d5f` 上完成 G14 已有代码的合并整改。业务入口、授权/步进验证先后、退款双人审批、审计与写锁边界、批量逐项取消和回执语义保持原实现；不增加产品功能、不改质量基线。

- 拆分审计构造/筛选/验链、退款校验与落库、分录校验与落库、处置结果留痕、批量作业阶段和隐私请求存储。
- 运营各列表共用分页计数与绑定参数处理；新旧管理入口共用同一个令牌比较实现，上游回执引用只保留一份解析。
- 命名限流默认值，以列名读取稳定 SQL 字段；SQL 与说明字符串整理为完整字面量。
- 五项门禁相对原基线：>60 行函数 41/41、>100 行 10/10、深嵌套 63/63、重复窗口 63/66、魔法数字 162/162。质量探针、门禁脚本与基线均未改动。
- 保留全部既有测试，补一条跨商户过滤+分页偏移回归：总数只计当前商户且先于 offset，越权商户过滤结果与总数均为空。
- Clippy `-D warnings`、格式、SBOM 与当前授权矩阵检查通过。最终云端结果以 #271 当前 head 检查为准。

本节是代码合并证据，不是 UI 全入口、真实供应商、生产接线或多端真机验收；原跨组集成请求仍按实际结果验收。

## 2026-12-24 #683 返工 R2b：原生 async 发布域、域内阈值、运行时同步与迁移演练

审计确认上一轮「Stage 3A 完成」结论不成立后，本批重做 G14 的 commerce 与 publishing 两条线：生产 `G14::with_direct` 不再安装 `UnavailableMoneyPort` / `UnavailableContentPort`，admin 依赖并调用真实域，admin schema 不再平行维护业务表。

### 1. commerce：完整走 `wxlike-commerce` + `wxlike-ledger`

- `wxlike-commerce` 新增公开 `backoffice` 域 API（`crates/features/commerce/src/backoffice.rs`）：商户目录 `commerce_merchants`、退款审批请求 `commerce_refund_requests`；订单投影复用 `commerce_orders`，商户卡券复用 `commerce_entitlements`（`kind=coupon`, issuer=merchant），核销复用真实发券/核销状态机，对账复用 `commerce_reconciliation_exceptions`，退款最终出账调用 `Commerce::request_refund` 真走 `commerce_refunds`/`ledger_*`，平账调用真实 `resolve_exception` 记分录。
- 双人退款阈值与金额判定已下沉 `wxlike-commerce`（`backoffice::DUAL_APPROVAL_THRESHOLD_CENTS` 与 `approve_merchant_refund(actor, refund_id, note)`）；admin 不再传 `requires_two` 布尔，无法绕过域级金额规则；`crates/features/commerce/tests/refund_dual_approval_domain.rs` 补域级绕过测试（高额单人仅进入 `partially_approved` 且不出账，第二个不同审批人才真实出账）。
- 退款状态机、同 idem 幂等、累计退款不超订单金额、容量校验均在域内完成；admin 的 `CommerceService` 只保留 RBAC、step-up、商户 scope、审计与 DTO 投影，不再写 `g14_merchant/card/card_redeem/order/refund/recon_diff`。
- `G14::with_direct` 接收组合根的 `Arc<wxlike_commerce::Commerce>`；server `Stack` 把已装配的同一个 commerce 传入嵌入式 admin（`server/src/admin_mount.rs`），独立/本地装配使用真实沙箱状态机 `Commerce::sandbox_in_memory()`（非 503、非 fixture 端口）。`UnavailableMoneyPort` / `FixtureMoneyPort` 已删除。
- 商户/订单/卡券读取、退款审批、对账差异查询与平账全部经域 API 返回；CSV 导出仍要求 PII 权限 + 本人会话 step-up，并保留公式前缀转义。

### 2. publishing：新增 `wxlike-publishing` 发布域

- 新增 crate `wxlike-publishing`：独立域 schema `publishing`，表 `review_item` / `mini_release` / `mini_app` / `service_config` / `visibility_command` / `release_command` / `runtime_visibility`；**原生 async 仓储**复用共享 `sqlx::PgPool`（全部 SQL 显式限定 `publishing.*`，无同步连接锁/`block_on`/独立 runtime）。`sqlx/sqlite` 只放进 `sqlite-tests` feature，基础依赖仅 postgres，不再让生产构建无条件编入 sqlite/flume；crate 已纳入 `scripts/adr28_async_db_guard.py` 的 `ENFORCED_ROOTS` 强制扫描，不加豁免。
- admin `PublishingService` 全链路改为 async（`ContentPort`/`DomainContentPort` 实际 `.await` 域方法），本地审计与 step-up 同步 DB 临界区仍经 blocking 池卸载；非 PG/测试用同一发布域的内存 SQLite 实现（仅 `sqlite-tests` feature）。`server` 默认启用 `local-sqlite` 并显式转发 `wxlike-admin/sqlite-tests` + `wxlike-publishing/sqlite-tests`，保证本地 SQLite profile 下嵌入式 admin 启动时 `PublishingDomain::in_memory()` 可用；纯 PG 精简构建可显式 `--no-default-features`。
- **真实小程序元数据（不伪造字段）**：`mini_app` 保存 `name/icon/description/origins`，`mini_release` 保存真实 `manifest_digest/package_url`（`migrations/0008` 增加列/表）。管理面创建 release 的请求体接受这些元数据，非空名称会 upsert `mini_app`；运行时 `/api/miniapps`、`/api/miniapps/{id}/releases` 直接读取上述真实列，不再令 `name=app_id`、`origins=[]`，不再用签名冒充 `manifest_digest`，也不再拼永远 501 的 `/api/miniapps/.../package` 作为 `package_url`。缺少元数据时返回空字段而不是假值。
- **服务目录列表与报价/下单统一走发布域异步 resolver**：`service-catalog` 的 `ServiceDirectory` 改为异步 `list_services` + `resolve_service`，`OrderService` 可注入目录与区域；`/api/services` 读 `runtime_services`，报价/下单经 `runtime_service` 校验启用、下架、区域与 revision，不再依赖空的 `Catalog::new()`。生产未配置真实供应商时，报价/下单经发布域目录解析后诚实返回 `blocked_external`（HTTP 501 `no provider configured`），而不是 `service not found`（404）。
- **控制面 E2E 经 admin `PublishingService`**：`server/tests/postgres_publishing_runtime_e2e.rs` 使用真实 `PublishingService`（Superadmin + RBAC 反例拒绝 Viewer + step-up 反例拒绝无窗口下架/恢复 + step-up 窗口 + 审计），经服务 upsert、带真实元数据的 release create/sign/publish/revoke、review submit/approve/take_down/restore 驱动，再打 `/api/miniapps`、releases、`/api/services`，并断言服务列表→报价到达 `blocked_external`、真实元数据、下架/恢复/撤回后的读面变化，以及 `visibility_commands` / `release_commands` 命令台账非空。

### 3. 迁移与删除旧表（历史不可改，前向补救）

- **历史迁移 0006 保持不可变**：`migrations/0006_publishing_domain_and_admin_table_drop.sql` 已恢复为 main 上的原样（上一轮曾错误改写已合入的历史迁移；`public.schema_migrations` 已记录旧 0006 的库不会重跑，改写无效且违规）。原样 0006 的行为仍是：建 publishing 表、迁移旧表数据、`DROP` 9 张 admin 平行表；它没有把 `admin.g14_card_redeem` 映射到 `commerce_redemptions`，旧 approved 退款也会被写成 `apply_ref='migrated'`。
- 新增**前向迁移** `migrations/0008_publishing_runtime_metadata_and_legacy_repair.sql`：
  - `ALTER TABLE publishing.mini_release ADD manifest_digest/package_url`；`CREATE TABLE publishing.mini_app`；
  - 将旧库中 `state='approved' AND apply_ref='migrated'` 的 `commerce_refund_requests` 修正为 `state='migration_hold'`、`apply_ref=''`（未经真实 ledger 出账不得冒充已执行）；
  - 若 `admin.g14_card_redeem` 仍存在（未跑旧 0006 或已从升级前备份恢复），确定性映射到 `commerce_redemptions`（`migrated-redeem:<id>`，actor 回填订单 actor，`ON CONFLICT DO NOTHING`）。
  - **不伪装恢复已丢数据**：旧 0006 已经 DROP 且无备份的 `card_redeem` 无法用 SQL 恢复，本迁移与文档明确要求运维从升级前备份补录，不伪造已恢复。`0007_publishing_runtime_visibility.sql` 为本分支新增的 `runtime_visibility` 表迁移。
- `crates/admin/tests/postgres_migration_rehearsal.rs`：在真实 PG 事务内重建旧 `admin.g14_*` 影子表与数据，**先执行原样历史 0006**（模拟已应用旧 0006 的库，断言旧 bug：9 张旧表全 DROP、旧 approved 退款 `apply_ref='migrated'`、`card_redeem` 未映射），**再执行前向 0008**（断言退款转为 `migration_hold`/空 `apply_ref`、旧表不重建、`mini_release` 新列与 `mini_app` 表存在、已丢失 redeem 不出现）；另增测试验证旧 `card_redeem` 保留/恢复时 0008 可确定性映射。整个演练事务回滚，不污染共享测试库。
- admin SQLite 迁移保持 `0006_drop_g14_parallel_tables.sql`（`SCHEMA_VERSION=6`）前向删除；`0001_g14_ops.sql` 历史文件保持原样。
- 订单 `external_no` 投影使用真实 `quote_ref`；商户打码、scope 过滤、卡券跨商户拒绝等原有契约保持。

### 4. 测试（真实域，不再以 fixture 通过验收）

- admin 单测与 `g14_03_publishing` / `g14_04_commerce` 全部改用真实 `Commerce::sandbox_in_memory()` 状态机与真实 `PublishingDomain`（真实 PG 走同一 API）；`g14_04` 的支付订单、卡券、退款、对账差异均由真实域创建，断言覆盖真实账簿 `verify_books()`、退款回执、重复审批幂等、真实 reconciliation exception/journal。
- PG 运行时/迁移测试统一使用 `sqlx::PgPool::connect(&url).await` 直接取共享 async pool，**不再在 `#[tokio::test]` 内调用同步 `PostgresPool::open`**（后者内部 `block_on` 会触发 `Cannot start a runtime from within a runtime` 立即 panic）：涉及 `crates/admin/tests/postgres_migration_rehearsal.rs`、`crates/admin/tests/postgres_publishing.rs`、`server/tests/postgres_publishing_runtime_e2e.rs`、`crates/features/commerce/tests/postgres_commerce_backoffice.rs`。
- `crates/features/commerce/tests/postgres_commerce_backoffice.rs`（匹配 CI `pg_platform_tests.sh` 的 `postgres_commerce_*.rs` 自动发现）：在 PostgreSQL 上验证商户/卡券/订单投影/核销/退款审批真实出账与账簿平衡；`refund_dual_approval_domain.rs` 验证域级双人阈值无法绕过；`crates/admin/tests/postgres_publishing.rs` 在 PostgreSQL `publishing` schema 验证审核/服务配置/发行状态机/可见性、命令台账与运行时投影；`server/tests/postgres_publishing_runtime_e2e.rs` 验证管理面 PublishingService 驱动发布/撤回/下架/恢复后 `/api/miniapps`、releases、`/api/services`、`/api/quotes` 的真实结果。
- 更新 `crates/admin/tests/postgres_admin.rs`：断言 admin schema 不再存在 9 张旧表；根迁移 0005/0006/0007/0008 由 `scripts/pg_apply_root_migrations.sh` 自动应用。
- 本地无 PostgreSQL 服务，PG 用例仅做 `cargo check --all-targets` 编译；**不在本地宣称 PG 测试已执行/通过**，真实 PG 通过数以 PR 当前 head 的 CI `pg-integration` / `pg-migration` 实际日志为准。

### 5. 运行面与边界（R2b 返工后）

- `/api/miniapps`、`/api/miniapps/{id}/releases` 与 `/api/services` 已由组合根注入共享 `wxlike-publishing` 域实时投影；报价/下单经同一发布域异步目录 resolver。#734（#684 3B-3）合入后已把发布域注入叠加到其 `MiniPgStore` / `PgOrderStore` 后端装配之上，PG 模式继续使用原生 `AppState`/PG sidecar 句柄，不改变 #731/#734 分支历史。
- 非 PG 独立 `App::open` 使用内存真实域沙箱（无持久化）；生产嵌入式 server 使用组合根共享 `Commerce`、共享 `PgPool` 与发布域，不回退到内存。默认 `local-sqlite` profile 经正常依赖构建可启动嵌入式 admin 与发布域内存 SQLite 实现。

### 6. 验证命令与 CI 修复记录

- 本地通过：`cargo test -p wxlike-admin --lib`（150 passed）、`--test g14_03_publishing`（9 passed）、`--test g14_04_commerce`（7 passed）；`cargo test -p wxlike-commerce --test refund_dual_approval_domain`（2 passed）；`cargo test -p wxlike-service-catalog`；`cargo test -p wxlike-server --lib`（95 passed）、`--test mini_mount`（4 passed）、`--test discover_mount`（2 passed）。
- 编译：`cargo check -p wxlike-admin --all-targets`、`cargo check -p wxlike-server --all-targets`（含 PG async 测试目标）通过；PG 用例在无 `WXLIKE_TEST_PG_URL` 时 early-return/跳过。
- 正常依赖（不带 dev-dependency）构建/启动证据：`cargo build -p wxlike-server --bin wxlike-server`（默认 `local-sqlite` profile）成功；直接用该二进制运行 `bash tests/e2e/ci.sh`，非 PG 本地 profile 启动嵌入式 admin/发布域内存 SQLite 成功，e2e/smoke/restart/fault（含既有 tracked gaps 记录）/migration 全程通过；`cargo tree -p wxlike-server --no-default-features -e normal` 不含 `sqlx-sqlite/flume`，默认 profile 含（由 `local-sqlite -> sqlite-tests` 显式转发），且 `wxlike-publishing --no-default-features` 仅编入 `sqlx-postgres`。
- 守卫与格式：`python3 scripts/adr28_async_db_guard.py`、`scripts/guard_scope_guard.py`、`scripts/wallet_layering_guard.py`、`scripts/quality-gate.py`、`cargo fmt --all -- --check` 通过（结果以提交前实跑为准）。
- CI 红线逐项修复：
  - `pg-integration` / `pg-migration` 的 tokio runtime panic：由同步 `PostgresPool::open` 改为 `sqlx::PgPool::connect(&url).await`（见上），CI 结果看真实 passed 数；
  - `audit-rust` / `desktop`：`ui/src-tauri/Cargo.lock` 未随新增 `flume@0.12.0` / `sqlx-sqlite@0.9.1` 更新导致 `--locked` 失败，已重新生成 lock；
  - `audit-python`：SBOM 已用 `sourceaudit sbom generate` 重生成（含 `flume@0.12.0`、`sqlx-sqlite@0.9.1`），`sbom check` 通过；
  - `e2e` / `performance` / `image`：启动失败均为 `wxlike-publishing sqlite-tests feature is required for in-memory domain`，根因是 server 默认构建未转发 SQLite feature；已由 `local-sqlite` 默认 feature 修复，并补正常依赖（非 dev-dependency）构建/启动验证；
  - `gate` 的 `desktop-package` unexplained skip：根因是上游 `desktop` 因 Cargo.lock `--locked` 失败导致 dependant job 被跳过；`desktop` 修复并在全绿 run 中重跑后该 skip 消失；
  - Windows shard0 `seq_concurrency_api`：失败为并发发送期间 watcher WS 被对端 reset/关闭（`stream reset by peer`），与本 PR 改动模块无直接关系（未改 MQ/WS 传输），在后续 run 重跑核对；不把它当作已通过。
- 独立 verifier 终审记录与最终 CI run URL 以 PR #735 评论为准。
