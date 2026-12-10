//! G09 桌面端通话编排 crate（features 层）。
//!
//! 定位（见 `docs/full-platform-delivery/teams/G09.md` 与
//! `contracts/domains/calls/contract.json`）：
//!
//! * [`call_state`]：**本端**呼叫状态机（idle→ringing→connecting→connected→ended），
//!   成员加入/离开/拒接/超时、并发与重入保护。服务端权威裁决在 `wxlike-rtc::call_session`，
//!   这里只做桌面端本地投影与命令编排，**不伪造连通**。
//! * [`snapshot`]：会话快照持久化接口（trait + 内存实现；SQLite 适配器待 G00/G10 接线）。
//! * [`engine`]：真实 RTC 引擎缺失时的 adapter trait 与显式 `NOT_IMPLEMENTED`/`UNAVAILABLE`
//!   错误（LiveKit sidecar 未接、str0m 冷备不得承载在线通话）。
//!
//! G09-05 直播观众观看/恢复状态机与断流重连策略落在 `wxlike-rtc::live_viewer`
//! （与服务端 `live_session` 同 crate，便于桥侧复用），本 crate 不重复实现。
//!
//! 注册协议（desktop-bridge-contract.md 第七节）：本 crate 是 G09 独占写权限内的新 crate，
//! 尚未加入根 `Cargo.toml` workspace members；由 R1 在波次结束时登记。桥侧碎片见
//! `ui/src-tauri/src/core_bridge/domains/calls.inc`。旧 Web UI 前端参考实现已随
//! `legacy-ui-final` tag 退役（见 docs/old-ui-retirement.md），新 UI 前端在 `apps/desktop-web/src/win/`。

pub mod call_state;
pub mod engine;
pub mod snapshot;

pub use call_state::{
    CallEvent, CallMachineError, CallPhase, CallRegistry, CallRole, CallSessionMachine,
    EndReason as CallEndReason, Member, MemberStatus, Transition,
};
pub use engine::{
    ColdStandbyStr0mAdapter, EngineError, EngineStatus, LiveKitSidecarAdapter, RtcEnginePort,
    SidecarProbe, UnavailableSidecarProbe,
};
pub use snapshot::{
    CallSessionSnapshot, CallSnapshotStore, InMemoryCallSnapshotStore, SnapshotError,
};
