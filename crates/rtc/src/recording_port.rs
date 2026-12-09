//! G09-04 录制权限门与存储 sink 缺省实现。
//!
//! [`crate::recording::RecordingSession`] 已实现"发起 → 成员同意 → 开始 → 停止"
//! 的同意状态机，[`crate::recording::RecordingSink`] 是媒体存储端口。本模块补
//! 两块缺口：
//!
//! * [`RecordingAuthorizer`]：**发起者权限**授权端口（服务端权限门）。未配置授权
//!   服务时缺省 [`DenyAllRecordingAuthorizer`] fail-closed 拒绝，绝不默认允许录制；
//! * [`UnavailableRecordingSink`]：G04 媒体存储/对象存储未挂载时的 sink，
//!   `begin/write/finish` 全部明确失败，**不返回编造的 RecordingArtifact**
//!   （bytes/frames 不得伪造），`abort` 幂等清理。
//!
//! 成员同意仍由 `RecordingSession::consent_to_record` 负责；本门只回答"发起者有没有
//! 资格发起录制"，两者串联后才允许进入同意流程。

use crate::recording::{RecordingArtifact, RecordingSink};

/// 录制权限错误。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RecordingPermissionError {
    #[error("录制权限授权服务未接入（G04/权限门待 R1/G00 接线）：{0}")]
    NotConfigured(String),
    #[error("用户 {actor} 无权录制通话 {call_id}：{reason}")]
    Denied {
        actor: String,
        call_id: String,
        reason: String,
    },
    #[error("录制同意状态非法：{0}")]
    Consent(String),
}

/// 录制发起者授权端口。真实实现由服务端权限/角色（主播、管理员、合规策略）注入。
pub trait RecordingAuthorizer: Send + Sync {
    /// 校验 `actor` 是否可对 `call_id` 发起录制；`participants` 供策略判断。
    fn authorize(
        &self,
        actor: &str,
        call_id: &str,
        participants: &[String],
    ) -> Result<(), RecordingPermissionError>;
}

/// 缺省授权器：fail-closed，授权服务未接线前拒绝一切录制请求。
#[derive(Debug, Default)]
pub struct DenyAllRecordingAuthorizer;

impl RecordingAuthorizer for DenyAllRecordingAuthorizer {
    fn authorize(
        &self,
        actor: &str,
        call_id: &str,
        _participants: &[String],
    ) -> Result<(), RecordingPermissionError> {
        Err(RecordingPermissionError::NotConfigured(format!(
            "录制权限授权服务未接入（G04 录制/权限门待 R1/G00 接线）；拒绝 {actor} 录制 {call_id}"
        )))
    }
}

/// 录制权限门：先过发起者授权，再交给 `RecordingSession` 走成员同意。
#[derive(Debug, Default)]
pub struct RecordingPermissionGate<A: RecordingAuthorizer> {
    authorizer: A,
}

impl<A: RecordingAuthorizer> RecordingPermissionGate<A> {
    pub fn new(authorizer: A) -> Self {
        Self { authorizer }
    }

    pub fn check(
        &self,
        actor: &str,
        call_id: &str,
        participants: &[String],
    ) -> Result<(), RecordingPermissionError> {
        self.authorizer.authorize(actor, call_id, participants)
    }
}

/// 缺省录制存储 sink：G04 媒体存储未挂载时明确失败，不写假文件、不造 artifact。
#[derive(Debug, Default)]
pub struct UnavailableRecordingSink;

impl RecordingSink for UnavailableRecordingSink {
    fn begin(&mut self, call_id: &str, e2ee: bool) -> Result<(), String> {
        Err(format!(
            "录制存储未接入（G04 媒体存储/对象存储未挂载）：call={call_id}, e2ee={e2ee}；\
             不创建假录制文件"
        ))
    }

    fn write(&mut self, _data: &[u8]) -> Result<(), String> {
        Err("录制存储未接入，拒绝写入媒体帧".to_string())
    }

    fn finish(&mut self) -> Result<RecordingArtifact, String> {
        Err("录制存储未接入，无法封存录制 artifact（不返回伪造的 bytes/frames）".to_string())
    }

    fn abort(&mut self) {
        // 没有真实资源需要清理；幂等成功。
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deny_all_authorizer_fails_closed() {
        let gate = RecordingPermissionGate::new(DenyAllRecordingAuthorizer);
        let err = gate
            .check("alice", "c1", &["alice".into(), "bob".into()])
            .unwrap_err();
        assert!(matches!(err, RecordingPermissionError::NotConfigured(_)));
    }

    #[test]
    fn unavailable_sink_never_produces_artifact() {
        let mut sink = UnavailableRecordingSink;
        assert!(sink.begin("c1", false).is_err());
        assert!(sink.write(&[1, 2, 3]).is_err());
        assert!(sink.finish().is_err());
        sink.abort(); // 不 panic
    }
}
