# M-07：隐私导出/注销从"记账占位"改为域侧终态 + 一次性取件

审计证据：`crates/admin/src/jobs.rs:583-734`（只改 metadata/token hash/local
state）、`crates/admin/src/g14.rs:1451-1523`（download 只回请求元数据与备注）、
generic `finish` 无生产调用方。结果就是合规请求可以显示"已完成"，但既没有
导出产物，也没有真的删数据。

## 根因

1. adminx 的隐私票据是自闭环的：申请、完成、下载全在本地状态机里，平台侧
   没有任何对应作业。`done` 只代表"管理员点了完成"。
2. 下载接口回的是票据元数据（request id、申请人、备注），不是数据本体；
   令牌也没有消费语义，同一个 token 可以反复取。
3. 注销只是把票据标记成已完成，没有"会话撤销/各域清点"这些可核对的终态。

## 修复

**平台：真实的域侧作业（`crates/platform/src/identity_admin.rs`、`domain/identity_admin.rs`）**

新增三条管理端路由，全部要求 `Audience::Admin` 会话 + 操作者/理由留痕：

- `POST /api/admin/identity/users/{id}/privacy/{kind}`（`export`/`delete`）：
  `export` 走 `request_export_job`，`delete` 走 `schedule_deletion`（先撤销
  该用户全部会话，再按域清点删除）。返回 `AdminPrivacyJobView`。
- `GET  /api/admin/identity/users/{id}/privacy/jobs/{job}`：作业状态；别人的
  作业按 404 处理，不泄露存在性。
- `GET  /api/admin/identity/users/{id}/privacy/jobs/{job}/artifact`：产物原文，
  `application/json` + `no-store`。未 `done` → 409。

两类作业的 `artifact` 语义不同，取件必须分开：导出作业存的是媒体仓内容摘要，
经 `Platform::admin_job_artifact` 按摘要读字节；注销作业存的是"每域清掉多少
行"的清点摘要本身，直接回原文（它不可能是媒体 id，之前把它当媒体摘要读就会
得到 `malformed media id`）。

**adminx：一次性令牌 + 终态证据（`crates/admin/src/privacy_port.rs`、`jobs.rs`）**

- 新端口 `PrivacyPort`（`start`/`job`/`artifact`），生产实现 `HttpPrivacyPort`
  调上面三条路由，测试实现 `FixturePrivacyPort` 可显式 `finish`/`fail`。
- 迁移 `crates/admin/migrations/0002_privacy_evidence.sql`：`g14_privacy_evidence`
  以 `request_id` 为 PK，记 `domain_job_id/domain_kind/domain_state`、
  `artifact_sha/artifact_size/artifact BLOB/fetched_at/claimed_at`。
  `SCHEMA_VERSION = 2`，`prepare` 按版本逐级升级，回滚先 V2 再 V1。
- 申请：先落票据，再调域侧 `start`；域侧失败就删掉票据并记 `Failed` 审计，
  不留一张"看起来在跑"的假单。
- `refresh`：拉域侧状态；`done` 时再取产物字节，校验非空、字节数与域侧
  `bytes` 一致，算 sha256 落库；未 `done` 只更新 `domain_state`。
- `fulfill`：只允许 `pending`，且必须先 `refresh` 到 `domain_state=="done"`
  且有产物，否则 422（"域侧作业还在 …/done 但没有产物"）。成功才写
  `fulfilled` 与 `domain_job=… state=done artifact_sha=… bytes=…` 备注。
- `claim`：同一把锁内校验 token、过期、`fulfilled`、产物存在，然后
  `UPDATE … SET claimed_at=? WHERE request_id=? AND claimed_at IS NULL`；
  改 0 行即 403。令牌单次使用由数据库条件更新保证，不靠内存标记。
- 下载响应改为产物字节（`Content-Disposition: attachment`），不再是票据 JSON。

## 测试

平台集成（`crates/platform/tests/privacy_admin.rs`，3 条）：

- `admin_export_produces_a_real_artifact_only_after_the_domain_finishes`：
  申请导出 → 作业 `queued` 时取产物 409；完成后 GET 到真实字节（内容含
  用户数据），非管理员 403。
- `admin_delete_revokes_sessions_and_reports_purge_counts_only_when_done`：
  注销后原用户会话立即失效；作业未 `done` 前不给产物；完成后产物是逐域
  清点 JSON 数组（不是媒体摘要）。
- `admin_privacy_endpoints_refuse_a_non_admin_operator`：普通用户 token 对
  三条路由全部拒绝。

adminx 单元（`jobs.rs`）：`privacy_download_needs_a_done_domain_job_and_is_single_use`、
`privacy_request_failure_leaves_no_phantom_ticket`、
`privacy_fulfill_refuses_a_failed_domain_job`、
`privacy_export_needs_superadmin_and_delete_needs_destructive`、
`fulfilled_privacy_request_cannot_be_fulfilled_twice` 等；`cargo test -p
wxlike-admin --lib` 146 passed。

adminx 集成：`g14_05_jobs.rs::privacy_export_token_is_the_only_way_to_fetch`
覆盖"未完成不能交付 → 域侧 finish → fulfill → 取到产物 → 同 token 二次 403"；
`g14_01_authn_order.rs::privacy_download_stays_token_bound` 覆盖未交付 422 与
交付后 200。这两个二进制在本机（4 核 + 网络盘）链接时间不可控，运行时交给
CI 的 `cargo test --workspace`，本地只做了 `cargo check --tests`。

## 影响面

- 隐私请求不再能"本地点完成"：必须域侧作业 `done` 且有非空产物，才能
  `fulfill`；下载只发生在 `fulfilled` 之后，且每个令牌只能用一次。
- 注销申请现在会真的撤销会话并触发逐域删除；返回/留存的清点摘要可用于
  核对删了多少行，但**不**承诺跨域事务原子性——各域独立清点，失败会体现
  在作业 `failed` 与错误文本里。
- 导出产物是域侧生成的 JSON，adminx 只做字节转发与摘要留证；产物大小上限
  64 MiB，空产物按上游错误处理。
- 既有票据（迁移前）没有 `domain_job_id`，不能 `fulfill`，只能走人工核查；
  迁移不回填，避免伪造终态。

## 验证

- `cargo test -p wxlike-platform --test privacy_admin`：3 passed。
- `cargo test -p wxlike-admin --lib`：146 passed（本批修改前一次完整运行）。
- `cargo clippy -p wxlike-admin -p wxlike-platform --tests --all-features -- -D warnings`：
  通过；`cargo fmt --all -- --check`：通过。
- unwrap 70 → 70（+0）；`Platform methods: 281 (pub=0)`；authz 252/252 PASS
  （admin=23 / public=12 / user=217）。
- 未在真实部署（平台进程 + adminx + 媒体仓）上跑端到端；本批证据是集成
  测试级别，部署验收仍需一次真实导出/注销演练。

## CI 收尾（`ac30a44` 之后）

`ac30a44` 的 `ci` 红在两个 job，都是本批引入的形状问题，不是语义回退：

- `doc`：`crates/admin/src/upstream.rs::get_raw` 的文档用 ``[`error_text`]``
  链到私有项，`-D warnings` 下 `rustdoc::private-intra-doc-links` 直接报错。
  改成普通代码字面量，口径不变。
- `audit`（C10 / C0-C11 gate）：ADR-28 守卫把 `FixturePrivacyPort` 当成
  "async 里持同步查库锁"——它锁的是作业台账 `Mutex<FixtureState>`，没有
  SQLite 连接；同时 `refresh` / `fulfill` / `deliver` 在 async 里直接调同步
  `get`，这一条是真违规。

修法与守卫既有机制对齐：

- `refresh` / `fulfill` / `deliver` 改走 `store.blocking(...)` 的新
  `PrivacyService::get_async`，锁不跨 `await`；同步 `get` 保留给同步调用方。
- `FixturePrivacyPort` 登记进守卫的 `NON_DB_IMPL_TYPES`（与 `identity.rs::FixturePort`、
  `publishing.rs::FixtureContentPort` 同款，按"文件 + 类型"精确豁免，块内出现
  `db().lock()` 仍会自动失效），`scripts/guard_scope_guard.py` 复核 9 个
  async+DB crate 无违规。

本地复核（修复后）：`cargo doc -p wxlike-admin --no-deps` 通过；
`python3 scripts/adr28_async_db_guard.py` 0 违规（311 个生产文件）；
`ci/jobs` 的 `Adr28AsyncDbGuardTest` 9 passed；`cargo test -p wxlike-admin --lib`
146 passed；`cargo clippy -p wxlike-admin --all-targets -- -D warnings` 通过；
`cargo fmt --all -- --check` 通过。adminx 的两个集成二进制仍按上文约定交给
CI 的 `cargo test --workspace`。
