//! 通话/直播控制面、直播弹幕与通话注册表只读检查。

use crate::error::Result;
use crate::Platform;

/// Realtime 门面的通话/直播控制切片。
///
/// 平台外真正的调用点是 `sfu` 的成员判定与集成测试（测试也是外部 crate）；
/// HTTP 面自己走 `pub(crate)`，不需要这层。trait 存在的意义是让调用方
/// 只说"我要开会/开播"，而不是认识 `Platform` 的其余方法。
#[async_trait::async_trait]
pub trait RealtimeCalls {
    async fn conv_member_allowed(&self, conv: &str, user: &str) -> Result<bool>;
    async fn call_state(&self, conv: &str, user: &str) -> Result<Option<crate::CallView>>;
    async fn start_call(&self, conv: &str, user: &str, capacity: usize) -> Result<()>;
    async fn join_call(&self, conv: &str, user: &str) -> Result<()>;
    async fn leave_call(&self, conv: &str, user: &str) -> Result<()>;
    async fn mute_in_call(
        &self,
        conv: &str,
        actor: &str,
        target: &str,
        track: wxlike_rtc::room::Track,
        muted: bool,
    ) -> Result<()>;
    async fn mute_all_in_call(
        &self,
        conv: &str,
        actor: &str,
        track: wxlike_rtc::room::Track,
        muted: bool,
    ) -> Result<usize>;
    async fn kick_from_call(&self, conv: &str, actor: &str, target: &str) -> Result<()>;
    async fn lock_call(&self, conv: &str, actor: &str, locked: bool) -> Result<()>;
    async fn record_call(&self, conv: &str, actor: &str, recording: bool) -> Result<()>;
    async fn hand_in_call(&self, conv: &str, user: &str, raised: bool) -> Result<()>;
    async fn transfer_call(&self, conv: &str, actor: &str, target: &str) -> Result<()>;
    async fn call_egress(
        &self,
        conv: &str,
        user: &str,
        estimate_bps: u64,
    ) -> Result<wxlike_rtc::room::EgressPlan>;
    async fn post_call_signal(
        &self,
        conv: &str,
        actor: &str,
        signal: wxlike_rtc::signal::Signal,
    ) -> Result<usize>;
    async fn take_call_signals(
        &self,
        conv: &str,
        user: &str,
    ) -> Result<Vec<wxlike_rtc::signal::Signal>>;
    async fn ingest_token(&self, channel: &str, stream_key: &str, ttl_ms: u64) -> String;
    async fn verify_ingest(&self, stream_key: &str, token: &str, now_ms: u64) -> Result<()>;
    async fn start_live(
        &self,
        channel: &str,
        actor: &str,
        recording: bool,
    ) -> Result<crate::LiveSession>;
    async fn stop_live(&self, channel: &str, actor: &str) -> Result<()>;
    async fn live_state(&self, channel: &str, user: &str) -> Result<crate::LiveState>;
    async fn join_live(&self, channel: &str, user: &str) -> Result<i64>;
    async fn leave_live(&self, channel: &str, user: &str) -> Result<i64>;
}

#[async_trait::async_trait]
impl RealtimeCalls for Platform {
    async fn conv_member_allowed(&self, conv: &str, user: &str) -> Result<bool> {
        Platform::conv_member_allowed(self, conv, user).await
    }

    async fn call_state(&self, conv: &str, user: &str) -> Result<Option<crate::CallView>> {
        Platform::call_state(self, conv, user).await
    }

    async fn start_call(&self, conv: &str, user: &str, capacity: usize) -> Result<()> {
        Platform::start_call(self, conv, user, capacity).await
    }

    async fn join_call(&self, conv: &str, user: &str) -> Result<()> {
        Platform::join_call(self, conv, user).await
    }

    async fn leave_call(&self, conv: &str, user: &str) -> Result<()> {
        Platform::leave_call(self, conv, user)
    }

    async fn mute_in_call(
        &self,
        conv: &str,
        actor: &str,
        target: &str,
        track: wxlike_rtc::room::Track,
        muted: bool,
    ) -> Result<()> {
        Platform::mute_in_call(self, conv, actor, target, track, muted)
    }

    async fn mute_all_in_call(
        &self,
        conv: &str,
        actor: &str,
        track: wxlike_rtc::room::Track,
        muted: bool,
    ) -> Result<usize> {
        Platform::mute_all_in_call(self, conv, actor, track, muted)
    }

    async fn kick_from_call(&self, conv: &str, actor: &str, target: &str) -> Result<()> {
        Platform::kick_from_call(self, conv, actor, target)
    }

    async fn lock_call(&self, conv: &str, actor: &str, locked: bool) -> Result<()> {
        Platform::lock_call(self, conv, actor, locked)
    }

    async fn record_call(&self, conv: &str, actor: &str, recording: bool) -> Result<()> {
        Platform::record_call(self, conv, actor, recording)
    }

    async fn hand_in_call(&self, conv: &str, user: &str, raised: bool) -> Result<()> {
        Platform::hand_in_call(self, conv, user, raised)
    }

    async fn transfer_call(&self, conv: &str, actor: &str, target: &str) -> Result<()> {
        Platform::transfer_call(self, conv, actor, target)
    }

    async fn call_egress(
        &self,
        conv: &str,
        user: &str,
        estimate_bps: u64,
    ) -> Result<wxlike_rtc::room::EgressPlan> {
        Platform::call_egress(self, conv, user, estimate_bps)
    }

    async fn post_call_signal(
        &self,
        conv: &str,
        actor: &str,
        signal: wxlike_rtc::signal::Signal,
    ) -> Result<usize> {
        Platform::post_call_signal(self, conv, actor, signal)
    }

    async fn take_call_signals(
        &self,
        conv: &str,
        user: &str,
    ) -> Result<Vec<wxlike_rtc::signal::Signal>> {
        Platform::take_call_signals(self, conv, user)
    }

    async fn ingest_token(&self, channel: &str, stream_key: &str, ttl_ms: u64) -> String {
        Platform::ingest_token(self, channel, stream_key, ttl_ms)
    }

    async fn verify_ingest(&self, stream_key: &str, token: &str, now_ms: u64) -> Result<()> {
        Platform::verify_ingest(self, stream_key, token, now_ms).await
    }

    async fn start_live(
        &self,
        channel: &str,
        actor: &str,
        recording: bool,
    ) -> Result<crate::LiveSession> {
        Platform::start_live(self, channel, actor, recording).await
    }

    async fn stop_live(&self, channel: &str, actor: &str) -> Result<()> {
        Platform::stop_live(self, channel, actor).await
    }

    async fn live_state(&self, channel: &str, user: &str) -> Result<crate::LiveState> {
        Platform::live_state(self, channel, user).await
    }

    async fn join_live(&self, channel: &str, user: &str) -> Result<i64> {
        Platform::join_live(self, channel, user).await
    }

    async fn leave_live(&self, channel: &str, user: &str) -> Result<i64> {
        Platform::leave_live(self, channel, user).await
    }
}

/// Realtime 门面的直播互动切片：弹幕只发给当前在房观众，不落库。
///
/// `async fn` 在 trait 里只服务于具体 `Platform`（不做 trait object），
/// 因此不需要 `Send` 约束；加 `allow` 是为了把这条边界写清楚。
#[async_trait::async_trait]
pub trait LiveOps {
    async fn send_danmaku(&self, channel: &str, user: &str, text: &str) -> Result<usize>;
}

#[async_trait::async_trait]
impl LiveOps for Platform {
    async fn send_danmaku(&self, channel: &str, user: &str, text: &str) -> Result<usize> {
        Platform::send_danmaku(self, channel, user, text).await
    }
}

/// 通话注册表的测试/运维检查口：只读快照，不允许改房间状态。
#[async_trait::async_trait]
pub trait CallInspector {
    fn calls(&self) -> &crate::CallRegistry;
}

#[async_trait::async_trait]
impl CallInspector for Platform {
    fn calls(&self) -> &crate::CallRegistry {
        Platform::calls(self)
    }
}
