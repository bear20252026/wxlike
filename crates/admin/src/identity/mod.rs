//! G14-02 用户、设备、群与申诉管理。
//!
//! 这个模块只做**运营编排**，三条边界必须说清：
//!
//! 1. **效果由域侧执行**。封号、撤设备、群治理的真实动作在 G02 的域里（会话失效、
//!    设备密钥作废、群成员缓存刷新都发生在平台进程内）。adminx 通过
//!    [`PlatformPort`] 发一条命令过去，**不**直接改平台库——绕过平台进程改库会留下
//!    "后台显示封了、服务其实还通"的静默不一致。
//! 2. **不可绕过 E2EE**。后台能看的只有 `METADATA_FIELDS` 白名单里的字段。模块里
//!    根本没有"取消息正文"的入口；`project` 反而会把任何非白名单字段丢掉。
//! 3. **危险动作两阶段**。先 `prepare` 拿确认令牌（带指纹与 TTL），再带上令牌执行。
//!    令牌一次性、绑指纹：换个对象/换个理由复用不了，重放也不行。
//!
//! 申诉工单的状态机在 [`CaseState`]，库里只落结果。误封必须能恢复、且恢复本身
//! 也要留痕——所以每个动作（含被拒的）都走 `AuditLog`。

mod helpers;
mod model;
mod service;

#[cfg(test)]
mod tests;

pub(crate) use model::batch_target_hash;
pub use model::{
    BatchPrep, BatchPreview, Case, CaseFilter, CaseState, Command, Confirmation, Confirmer,
    Dangerous, DirectPort, Effect, FixturePort, IdentityService, NewCase, PlatformPort, Preview,
    UnavailableIdentityPort,
};
pub use service::DangerRequest;
