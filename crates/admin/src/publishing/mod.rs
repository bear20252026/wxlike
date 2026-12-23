//! G14-03 内容、小程序与服务发布审核。
//!
//! 三条与"审核台"直觉不同的规矩：
//!
//! 1. **审核不等于签包**。`publish.decide` 与 `publish.sign` 是两个动作：
//!    审核岗（moderator）能判内容能不能上，发布岗（publisher）才能给包签名。
//!    权限分离在 [`crate::auth`] 的矩阵里，不靠前端藏按钮。
//! 2. **配置只存引用**。供应商密钥永远是 `vault://...` 引用；把明文贴进后台
//!    会在入口被拒（`check_key_ref`）。回执里也永远不回密钥，只回"有没有配"。
//! 3. **失败可重试但不重复建版本**。`idem` 是唯一键：同一次提交/发布重放，
//!    拿回的是同一条记录；域侧失败时状态停在原处，重试用同一个 `idem`。
//!
//! 下架/恢复/发布这些**真的会改线上状态**的动作通过 [`ContentPort`] 发给域侧
//! （G05 内容、G07 小程序、G08 服务目录），adminx 只留队列与审计。

mod helpers;
mod model;
mod service;

#[cfg(test)]
mod tests;

pub use model::{
    rules, ContentPort, Decision, FixtureContentPort, Item, ItemState, QueueFilter, Release,
    ReleaseState, RuleInfo, ServiceConfig, ServicePatch, Submission, UnavailableContentPort,
};
pub use service::PublishingService;
