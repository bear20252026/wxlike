//! 直播房间的角色门禁（G09-05）。
//!
//! [`SfuRoom`] 本身只回答"媒体能否转发、是否观众"；直播还需要把**谁可以发**
//! 绑定到主播/连麦名单上。`LiveRoom` 是这层薄封装：
//!
//! * 主播与连麦者才是 publisher；普通观众即使客户端偷偷 `write_audio`，
//!   也会在 SFU 的发布者过滤处被丢弃（见 `media_gates` 测试）；
//! * 连麦批准/取消直接切换发布权限，不需要重连；
//! * 停播立即清空全部参与者，释放 socket 与转发状态。

use std::collections::HashSet;

use crate::{JoinReply, SfuJoinError, SfuRoom};

#[derive(Debug, thiserror::Error)]
pub enum LiveRoomError {
    #[error("live room already stopped")]
    Stopped,
    #[error("session token belongs to another user")]
    IdentityMismatch,
    /// 连麦必须先经显式审批（`approve_cohost`），未审批不得入会发流。
    #[error("cohost approval required before joining")]
    NotApproved,
    /// 禁止通过连麦路径把 host 变成 cohost 或撤销房主发布权限。
    #[error("host privilege cannot be granted or revoked through the cohost path")]
    HostProtected,
    #[error(transparent)]
    Join(#[from] SfuJoinError),
}

/// 一个直播间的角色视图。`host` / `cohosts` 都是平台解析出的 user id。
pub struct LiveRoom {
    room: SfuRoom,
    host: String,
    /// 当前已入会的连麦者（publisher）。
    cohosts: HashSet<String>,
    /// 显式审批通过、允许以连麦身份入会的 user id；离开/被踢/撤销后清除，
    /// 重连必须重新审批（踢人后自动复核，不保留长期授权）。
    approved_cohosts: HashSet<String>,
    stopped: bool,
    stopped_viewers: usize,
}

impl LiveRoom {
    pub fn new(room: SfuRoom, host: impl Into<String>) -> Self {
        Self {
            room,
            host: host.into(),
            cohosts: HashSet::new(),
            approved_cohosts: HashSet::new(),
            stopped: false,
            stopped_viewers: 0,
        }
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn cohosts(&self) -> Vec<&str> {
        self.cohosts.iter().map(String::as_str).collect()
    }

    pub fn is_cohost(&self, user: &str) -> bool {
        self.cohosts.contains(user)
    }

    /// 是否已被显式批准连麦（审批状态，区别于当前是否在会）。
    pub fn is_approved_cohost(&self, user: &str) -> bool {
        self.approved_cohosts.contains(user)
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// 显式批准某用户连麦。host 永远不能被批准为 cohost（防止借审批把房主
    /// 降级/提权到连麦名单）；返回是否新增了审批。
    pub fn approve_cohost(&mut self, user: &str) -> bool {
        if user == self.host {
            return false;
        }
        self.approved_cohosts.insert(user.to_string())
    }

    pub fn viewer_connections(&self) -> usize {
        self.room.len()
    }

    pub fn media(&self) -> &SfuRoom {
        &self.room
    }

    pub fn media_mut(&mut self) -> &mut SfuRoom {
        &mut self.room
    }

    /// 主播推流加入。token 必须属于 `host`。
    pub fn join_host(
        &mut self,
        host: &str,
        token: &str,
        offer: serde_json::Value,
        video: bool,
    ) -> Result<JoinReply, LiveRoomError> {
        self.ensure_open()?;
        if host != self.host || self.room.resolve_user(token)? != self.host {
            return Err(LiveRoomError::IdentityMismatch);
        }
        Ok(self.room.join(token, offer, video)?)
    }

    /// 观众观看加入；永远不是 publisher。
    pub fn join_viewer(
        &mut self,
        token: &str,
        offer: serde_json::Value,
        video: bool,
    ) -> Result<JoinReply, LiveRoomError> {
        self.ensure_open()?;
        Ok(self.room.join_viewer(token, offer, video)?)
    }

    /// 连麦者加入。必须先经 [`Self::approve_cohost`] 显式审批，且 token 属于 `user`。
    ///
    /// 安全约束：
    /// * 未审批 → [`LiveRoomError::NotApproved`]（fail-closed，不允许"先入会再补批"）；
    /// * `user == host` → [`LiveRoomError::HostProtected`]：禁止通过连麦参数把房主
    ///   塞进 cohosts，否则后续 `revoke_cohost(host)` 会撤销房主发布权限；
    /// * 审批在入会/协商之前校验，失败不留半连接。
    pub fn join_cohost(
        &mut self,
        user: &str,
        token: &str,
        offer: serde_json::Value,
        video: bool,
    ) -> Result<JoinReply, LiveRoomError> {
        self.ensure_open()?;
        if user == self.host {
            return Err(LiveRoomError::HostProtected);
        }
        if self.room.resolve_user(token)? != user {
            return Err(LiveRoomError::IdentityMismatch);
        }
        if !self.approved_cohosts.contains(user) {
            return Err(LiveRoomError::NotApproved);
        }
        let reply = self.room.join(token, offer, video)?;
        self.cohosts.insert(user.to_string());
        self.room.set_publisher(user, true);
        Ok(reply)
    }

    /// 取消连麦：立即停止转发其上行，连接保留（他还可以继续看）。
    ///
    /// 同时清除审批状态：撤销后若要重新连麦必须重新 [`Self::approve_cohost`]。
    /// host 受保护：禁止经此路径撤销房主发布权限，返回 `false` 且不改动任何状态。
    pub fn revoke_cohost(&mut self, user: &str) -> bool {
        if user == self.host {
            return false;
        }
        let was_cohost = self.cohosts.remove(user);
        self.approved_cohosts.remove(user);
        if was_cohost {
            self.room.set_publisher(user, false);
        }
        was_cohost
    }

    /// 参与者离开或被踢时的统一清理：断开 SFU 连接，并从连麦名单与审批名单移除。
    ///
    /// 旧实现离开后 `cohosts` 残留，且踢人后审批仍在，可被直接重新入会；
    /// 现在离开/被踢即复核——审批失效，重连必须重新批准。
    pub fn leave_participant(&mut self, user: &str) {
        self.room.leave(user);
        self.cohosts.remove(user);
        self.approved_cohosts.remove(user);
    }

    /// 停播：断开所有连接并释放媒体资源。返回被断开的连接数。
    pub fn stop(&mut self) -> usize {
        if self.stopped {
            return self.stopped_viewers;
        }
        let users = self.room.participants();
        self.stopped_viewers = users.len();
        for user in users {
            // 走统一清理：断开连接并清连麦/审批名单（停播后审批全部失效）。
            self.leave_participant(&user);
        }
        self.cohosts.clear();
        self.approved_cohosts.clear();
        self.stopped = true;
        self.stopped_viewers
    }

    fn ensure_open(&self) -> Result<(), LiveRoomError> {
        if self.stopped {
            return Err(LiveRoomError::Stopped);
        }
        Ok(())
    }
}
