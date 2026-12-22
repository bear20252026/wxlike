//! #684 Stage 3B-2：identity 平台侧持久化端口（devices / keys / recovery）。
//!
//! HTTP 编排已迁至 `server/src/identity_mount`（`legacy` 子模块），server 经
//! `platform_call` / `Db::with_identity_exec` 调用本模块的 `impl Platform`
//! 方法；本模块只保留业务规则、类型与仓储（SQLite/PG 双后端，PG 经
//! `StorageSqlExec` / `with_identity_exec` 执行面）。
//!
//! `impl Platform` 方法放宽为 `pub` 供 server 组合根跨 crate 调用；仓储可见性
//! 保持 `pub(in crate::domain)`。旧 `/api/qr/tickets/*` secret 流已按任务口径
//! 收敛到 server 的 `/api/qr/login*` PKCE 流，其专属域/仓储文件已删除。

pub mod devices;
pub mod keys;
pub mod recovery;

pub(crate) mod repo;

pub use devices::{DeviceReg, DeviceRow, DeviceView};
pub use recovery::{ResetBody, CAPTCHA_TTL_MS, RECOVERY_TTL_MS};
