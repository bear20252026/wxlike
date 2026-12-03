//! 直播令牌：校验签名 / 时效 / 绑定与房间事实，以及主播令牌续期。
//!
//! 这些方法都是 [`LiveServer`] 的固有方法，按"令牌签发与校验"职责从原
//! `live_session.rs` 原样搬来；scope 分离与代次校验不变。

use super::*;
use crate::token::MediaClaims;

impl<S: LiveSideEffects> LiveServer<S> {
    /// 校验直播令牌：签名/时效/绑定 + 当前房间事实（结束、封禁、连麦名单）。
    pub fn verify_token(
        &self,
        token: &str,
        now_ms: u64,
        stream_id: &str,
        scope: MediaScope,
    ) -> Result<MediaClaims, LiveError> {
        if !matches!(
            scope,
            MediaScope::LivePublish | MediaScope::LiveWatch | MediaScope::LiveCohost
        ) {
            return Err(LiveError::Forbidden);
        }
        // 先验签名与 call/scope 绑定，再读房间事实：否则"别的直播间的令牌"
        // 会被误报成 NotFound，调用方拿不到真实原因。
        let claims = self.signer.verify(token, now_ms)?;
        if claims.call != stream_id {
            return Err(LiveError::Token(TokenError::WrongCall));
        }
        if claims.scope != scope {
            return Err(LiveError::Token(TokenError::WrongScope));
        }
        let stream = self.stream(stream_id).ok_or(LiveError::NotFound)?;
        if stream.state.is_ended() {
            return Err(LiveError::Ended);
        }
        if claims.generation != stream.generation {
            return Err(LiveError::Token(TokenError::StaleGeneration));
        }
        if stream.banned.contains(&claims.user) {
            return Err(LiveError::Banned);
        }
        match scope {
            MediaScope::LivePublish => {
                if claims.user != stream.host {
                    return Err(LiveError::Forbidden);
                }
                if !stream.state.is_live() {
                    return Err(LiveError::NotLive);
                }
            }
            MediaScope::LiveCohost => {
                if !stream.cohosts.contains(&claims.user) {
                    return Err(LiveError::Forbidden);
                }
                if !stream.state.is_live() {
                    return Err(LiveError::NotLive);
                }
            }
            MediaScope::LiveWatch => {
                if !stream.is_watching(&claims.user, &claims.device) {
                    return Err(LiveError::NotWatching);
                }
            }
            MediaScope::Call => return Err(LiveError::Forbidden),
        }
        Ok(claims)
    }

    /// 换发主播令牌（长直播续期）。
    pub fn refresh_publish_token(
        &self,
        host: &str,
        stream_id: &str,
        now_ms: u64,
    ) -> Result<String, LiveError> {
        let stream = self.stream(stream_id).ok_or(LiveError::NotFound)?;
        if stream.host != host {
            return Err(LiveError::Forbidden);
        }
        if !stream.state.is_live() {
            return Err(LiveError::NotLive);
        }
        self.issue(
            stream_id,
            host,
            "host",
            MediaScope::LivePublish,
            stream.generation,
            now_ms,
        )
        .map_err(LiveError::from)
    }
}
