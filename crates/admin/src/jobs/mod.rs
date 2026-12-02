//! G14-05 运营作业、隐私请求与可观测入口。
//!
//! 作业面只做三件事：**列出来、重试、取消**。真实工作（转码/推送/同步/导入）
//! 在各自域里跑，adminx 不改它们的逻辑，只把状态机与回执管住：
//!
//! * `retry` 只把**同一个**作业从 failed/cancelled 拉回 queued，`attempts + 1`；
//!   不新建作业行——"重试一次只恢复原作业"。
//! * `cancel` 是终态。批量作业在每一项之前查一次取消标记，所以取消能落在中间，
//!   回执里写清"处理了几条、剩几条没做"。
//! * 隐私导出/删除的下载令牌**只回一次**，库里只有哈希，且绑过期时间；
//!   除了申请者拿到的明文令牌，谁也读不到导出内容。
//!
//! 可观测面给的是脱敏指标（计数 + 审计链是否自洽），**没有**任意 shell、
//! 没有配置值、没有连接串。

mod health;
mod model;
mod privacy;
mod service;

#[cfg(test)]
mod tests;

pub use health::{health_summary, HealthSummary, RateLimiter};
pub use model::{ItemResult, Job, JobFilter, JobService, JobState, Receipt};
pub use privacy::{PrivacyKind, PrivacyRequest, PrivacyService};
