# G02 集成请求（身份 / 关系 / 安全）

本目录是**请求**，不是执行结果。根清单、路由挂载、迁移编号、生成绑定一律由 G00
串行执行；G02 只提交"我需要什么"与"我改了什么"。

## 通用约定

| 项 | 值 |
|---|---|
| 契约 | `contracts/domains/identity/contract.json`（identity-v1）、`relations/contract.json`（relations-v1）、`security/contract.json`（security-v1） |
| 契约 fixture | 各域 `fixtures/*.json`，其他组按 fixture 并行开发 |
| 迁移草稿 | `schema/proposals/G02/*.sql` + `README.md`（含回滚兼容说明） |
| 新增 workspace 成员 | `crates/features/identity`、`crates/features/relations`、`crates/features/security` |
| 测试 | `cargo test -p wxlike-identity -p wxlike-relations -p wxlike-security` |
| 门禁 | `cargo clippy --all-targets -- -D warnings`、`cargo fmt --check`、`python scripts/quality-gate.py` |

## 已由 G02 临时完成、请 G00 复核的两处根级改动

1. 根 `Cargo.toml` 的 `members` 追加三个 `crates/features/*`。
   理由：不加入 workspace，CI 不会编译这三个 crate，等于没有门禁。G00 的
   "生成绑定"流程请把它们纳入生成清单，避免下次重生成时丢失。
2. `crates/core/src/e2ee/mod.rs` 纯新增 `EncryptedEnvelope` 与 `seal_secret_blob` /
   `open_secret_blob`（该文件在 G02 的 exclusive roots 内），未改动任何既有签名。

## 尚未完成（不得据此标 ACCEPTED）

* ~~平台层 HTTP 路由与 handler 未接线~~：**G02-05（#114）已接线**
  （`crates/platform/src/account.rs` 的 preferences/profile/export/delete 四面 +
  `users.rs` 的 profile.update 收紧），其余各卡仍按各自 yaml 的 status 看。
  注意本卡的作业推进需要 G00 在 `server/src/lib.rs` 起
  `spawn_account_job_worker`（见 `G02-05.yaml` 的 `worker_mount`），
  没起之前真实进程里导出/注销永远停在 queued，**不得标验收通过**；
* G02-06 短信供应商 sandbox 证据（需真实凭据）；
* G02-07 真实手机扫真实桌面码证据（需 G10/G12 页面合入）。

逐条状态见 `docs/full-platform-delivery/handoff/G02-delivery.md`。

## 桌面桥碎片（R1 待注册，勿在碎片内自行 include）

`G02-bridge-fragment.yaml` 登记本轮新增的 `ui/src-tauri/src/core_bridge/domains/identity.inc`
（32 个 `identity.*` / `device.*` / `security.*` 处理器 + `g02_identity_router`）。
碎片已用最小桩工程 `cargo check --offline` 验证类型，但**尚未被 `core_bridge.rs` include**，
需桥 owner 按桌面桥契约第七节串行完成：`include!`、`route_for` 加 `("device", _) => g02_identity_router`
并对 `identity`/`security` 头做新旧分流、`IMPLEMENTED_ACTIONS`/catalog 登记与锁策略。
`relations.*` 不在本碎片重复（旧根 `core_bridge/relations.inc` 已存在）；
`security.privacy.evaluate` 因桥 HTTP-only 且 ui crate 不链接 features，显式返回 `NotImpl`。
详见 `docs/plan/identity.md` 第 3–4 节。
