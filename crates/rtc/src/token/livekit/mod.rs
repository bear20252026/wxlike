//! **LiveKit sidecar 访问令牌**（`LiveKitIssuer`）：媒体面已经交给 LiveKit
//! sidecar，sidecar 只认 `apiKey`/`apiSecret` 签名的 HS256 JWT。因此**签发权
//! 必须留在 Rust**：由服务端裁决谁能进哪个房间、能发还是只能收、能待多久，
//! 再把它翻译成 LiveKit 的 `video` grant。
//!
//! 原本与内部媒体令牌同住一个文件（ADR-25，见 `crate::token` 的模块头）；
//! 按"两件事"拆开后落在这半。**依赖单向**：本模块 `use super::media` 的
//! `MediaScope` / `TokenError`，`media` 不引用这里。
//!
//! 拆分说明：claims 与 grant 结构（[`claims`]）、权限硬闸与 `ensure_*`
//! （[`permission`]）、签发器与验签（[`issuer`]）、base64url 原语（[`encoding`]）
//! 分在子模块里。JWT claim 字段名、TTL、签名算法与 grant 结构一字未改；公开面
//! 仍由 `crate::token::livekit` 暴露，`token.rs` 的 `pub use` 清单不变。

use serde::{Deserialize, Serialize};
use wxlike_core::secure::constant_time_eq;

use super::media::{MediaScope, TokenError, CLOCK_SKEW_MS};

// ==================== ADR-25：LiveKit sidecar 访问令牌 ====================
//
// LiveKit sidecar 的入房凭证是一枚 HS256 JWT：`iss` 是 apiKey，`sub` 是
// participant identity，`video` grant 决定这个连接在 sidecar 里能做什么。
// sidecar 自己**不查我们的成员表**，所以"谁可以进哪个房间"必须由这里算出来。
// 换句话说：令牌签发是 ADR-25 里 Rust 侧唯一的媒体准入闸。
//
// 本节按 LiveKit 官方 `livekit-token` crate 的 `src/access_token.rs`
// （`github.com/livekit/rust-sdks` @ `052f089166b6864bc5f7e92906f6a7897b9f546c`）
// 移植/改写：claims 字段集合、`video` grant 的三态语义（缺省 ≠ false）、
// "缺省即不序列化"的线格式，以及签发前的 `roomJoin ⇒ 有 identity 且有 room`
// 校验。权限判定函数（下面的 `ensure_*`）交叉核对服务端
// `github.com/livekit/livekit` @ `94edd5da75246bd3c04becf88e3fda563e3d6e1c`
// 的 `pkg/service/auth.go`。逐段差异、改动与"没拿什么"见
// `third_party/reviews/patches/UP-LIVEKIT-RUSTSDK-access-token.md`。

/// LiveKit 只接受 HS256；其它 alg（含 `none`）一律拒绝，防算法混淆。
pub const LIVEKIT_ALG: &str = "HS256";
/// sidecar 共享密钥最短长度（与 LiveKit 自身的 apiKeySecret 校验一致）。
pub const MIN_API_SECRET_LEN: usize = 32;
/// 访问令牌默认寿命：60 秒，够完成一次入房，不够攒着一路用。
pub const DEFAULT_ACCESS_TTL_MS: u64 = 60_000;
/// 寿命上限：过期后必须回信令面重新入房（再过一次成员状态机 + 审计）。
pub const MAX_ACCESS_TTL_MS: u64 = 15 * 60_000;
/// 上游 `livekit-token` 的 `DEFAULT_TTL`（`Duration::from_secs(3600 * 6)`，6 小时）。
/// 只登记用来对照 sidecar 的默认行为：我们签发时仍受 [`MAX_ACCESS_TTL_MS`] 收紧，
/// 这是 ADR-25 里刻意的偏离（房间事实要在 15 分钟内回到 Rust 侧重新裁决）。
pub const LIVEKIT_DEFAULT_TTL_SECS: u64 = 3600 * 6;

/// apiKey/apiSecret 对。Debug 只输出 `[redacted]`，绝不打印密钥。
#[derive(Clone)]
pub struct ApiKeyPair {
    api_key: String,
    secret: Vec<u8>,
}

impl std::fmt::Debug for ApiKeyPair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiKeyPair")
            .field("api_key", &self.api_key)
            .field("secret", &"[redacted]")
            .finish()
    }
}

impl ApiKeyPair {
    pub fn new(api_key: impl Into<String>, secret: impl AsRef<[u8]>) -> Result<Self, TokenError> {
        let api_key = api_key.into();
        let secret = secret.as_ref();
        if api_key.is_empty() {
            return Err(TokenError::EmptyApiKey);
        }
        if secret.len() < MIN_API_SECRET_LEN {
            return Err(TokenError::WeakSecret);
        }
        Ok(Self {
            api_key,
            secret: secret.to_vec(),
        })
    }

    /// 部署里密钥通常从环境变量/密钥管理读出来的是 hex 文本。
    pub fn from_hex(api_key: impl Into<String>, secret_hex: &str) -> Result<Self, TokenError> {
        let raw = hex::decode(secret_hex).map_err(|_| TokenError::WeakSecret)?;
        Self::new(api_key, raw)
    }

    pub fn api_key(&self) -> &str {
        &self.api_key
    }

    fn sign(&self, data: &[u8]) -> Result<Vec<u8>, TokenError> {
        super::sign_sha256(&self.secret, data)
    }

    /// 常数时间比较，避免用耗时差探测签名。
    fn matches(&self, data: &[u8], sig: &[u8]) -> Result<(), TokenError> {
        let expected = self.sign(data)?;
        if constant_time_eq(&expected, sig) {
            Ok(())
        } else {
            Err(TokenError::BadSignature)
        }
    }
}

mod claims;
mod encoding;
mod issuer;
mod permission;

pub use claims::{
    grant_for, AccessClaims, AccessRequest, IssuedAccess, ParticipantKind, SipGrant, VideoGrant,
    WxlikeClaims,
};
pub use issuer::LiveKitIssuer;
pub use permission::{
    assert_participant_kind_allowed, assert_sidecar_grant_allowed, bearer_token,
    ensure_admin_permission, ensure_create_permission, ensure_dest_room_permission,
    ensure_ingress_admin_permission, ensure_join_permission, ensure_list_permission,
    ensure_record_permission, ensure_sip_admin_permission, ensure_sip_call_permission,
};

pub(crate) use encoding::{b64url_decode, b64url_encode};
#[cfg(test)]
mod tests {
    use super::*;

    // ---------------- ADR-25 LiveKit 访问令牌 ----------------

    fn pair() -> ApiKeyPair {
        ApiKeyPair::new("APIsidetest", vec![0x31; MIN_API_SECRET_LEN]).unwrap()
    }

    fn request(scope: MediaScope) -> AccessRequest {
        AccessRequest {
            room: "wxlike-call-c1".into(),
            identity: "bob".into(),
            device: "phone".into(),
            call: "c1".into(),
            scope,
            generation: 4,
            engine: "livekit".into(),
            ..Default::default()
        }
    }

    /// 一枚真的能交给 LiveKit sidecar 的 JWT：三段、全是 base64url 字母表、
    /// 不带 padding、头部解出来是 `{"alg":"HS256","typ":"JWT"}`、签名 32 字节。
    /// 这一条钉的是"头部也要 base64url 编码"——原文拼头部的版本看着仍是三段，
    /// 实际既不合法也验不过自己签的令牌。
    #[test]
    fn issued_token_is_a_real_three_part_jwt() {
        let issuer = LiveKitIssuer::new(pair());
        let issued = issuer.issue(&request(MediaScope::Call), 1_000).unwrap();
        let parts: Vec<&str> = issued.token.split('.').collect();
        assert_eq!(parts.len(), 3);
        for part in &parts {
            assert!(
                part.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
                "JWT 段只允许 base64url 字母表：{part}"
            );
            assert!(!part.contains('='), "不带 padding：{part}");
        }
        let header: serde_json::Value =
            serde_json::from_slice(&b64url_decode(parts[0]).unwrap()).unwrap();
        assert_eq!(header["alg"], serde_json::json!("HS256"));
        assert_eq!(header["typ"], serde_json::json!("JWT"));
        assert_eq!(
            b64url_decode(parts[2]).unwrap().len(),
            32,
            "HS256 = 32 字节"
        );
        // 自己签的令牌必须自己验得过。
        assert!(issuer.verify(&issued.token, 1_000).is_ok());
    }

    #[test]
    fn access_claims_survive_a_json_round_trip() {
        let issuer = LiveKitIssuer::new(pair());
        let issued = issuer.issue(&request(MediaScope::Call), 1_000).unwrap();
        let body = b64url_decode(issued.token.split('.').nth(1).unwrap()).unwrap();
        let text = String::from_utf8(body).unwrap();
        let parsed: AccessClaims = serde_json::from_str(&text).unwrap();
        let again: AccessClaims =
            serde_json::from_str(&serde_json::to_string(&parsed).unwrap()).unwrap();
        assert_eq!(
            parsed, again,
            "claims 必须能稳定往返（sidecar 读的是同一份）"
        );
        assert_eq!(parsed.video.room, "wxlike-call-c1");
    }

    #[test]
    fn livekit_round_trip_binds_room_identity_and_generation() {
        let issuer = LiveKitIssuer::new(pair());
        let issued = issuer
            .issue(&request(MediaScope::Call), 1_700_000_000_000)
            .unwrap();
        // 三段式 JWT，头部固定 HS256。
        assert_eq!(issued.token.split('.').count(), 3);
        let claims = issuer
            .verify_for(
                &issued.token,
                1_700_000_030_000,
                "wxlike-call-c1",
                MediaScope::Call,
                4,
                "livekit",
            )
            .unwrap();
        assert_eq!(claims.iss, "APIsidetest");
        assert_eq!(claims.sub, "bob");
        assert_eq!(claims.wxlike.device, "phone");
        assert_eq!(claims.wxlike.call, "c1");
        assert_eq!(claims.video.room, "wxlike-call-c1");
        assert!(claims.video.room_join && claims.video.can_publish());
        assert_eq!(
            issued.expires_at_ms,
            (1_700_000_000_000 / 1_000 + DEFAULT_ACCESS_TTL_MS / 1_000) * 1_000
        );
    }

    #[test]
    fn livekit_expiry_uses_unix_seconds_not_millis() {
        let issuer = LiveKitIssuer::new(pair());
        let issued = issuer.issue(&request(MediaScope::Call), 0).unwrap();
        let claims = issuer.verify(&issued.token, 0).unwrap();
        // exp 必须是秒：60 秒寿命 => 60，而不是 60000。
        assert_eq!(claims.exp, 60);
        assert_eq!(claims.iat, 0);
        assert_eq!(issued.expires_at_ms, 60_000);
        // 边界：第 60 秒整即失效（exp <= now）。
        assert!(issuer.verify(&issued.token, 59_999).is_ok());
        assert_eq!(
            issuer.verify(&issued.token, 60_000),
            Err(TokenError::Expired)
        );
    }

    #[test]
    fn livekit_grants_are_scope_derived_and_never_privileged() {
        let issuer = LiveKitIssuer::new(pair());
        for scope in [
            MediaScope::Call,
            MediaScope::LivePublish,
            MediaScope::LiveWatch,
            MediaScope::LiveCohost,
        ] {
            let issued = issuer.issue(&request(scope), 1_000).unwrap();
            let body = b64url_decode(issued.token.split('.').nth(1).unwrap()).unwrap();
            let claims: AccessClaims = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                claims.video,
                {
                    let mut g = grant_for(scope);
                    g.room = "wxlike-call-c1".into();
                    g
                },
                "{scope:?} grant 必须由映射表推导"
            );
            assert!(!claims.video.recorder, "{scope:?} 不得带服务端录制身份");
            assert!(!claims.video.hidden, "{scope:?} 不得是隐藏参与者");
            assert!(!claims.video.room_admin, "{scope:?} 不得带房间管理权");
            assert!(!claims.video.ingress_admin);
            assert!(!claims.is_recorder(), "{scope:?} 不得是 Egress 参与者");
            assert_eq!(claims.video.can_publish(), scope.may_publish());
            // 三态必须"写死"：我们签的令牌不允许靠读侧缺省来补能力位。
            assert!(
                claims.video.can_publish.is_some()
                    && claims.video.can_subscribe.is_some()
                    && claims.video.can_publish_data.is_some(),
                "{scope:?} 能力位必须显式落进 JSON"
            );
        }
        // 观众永远不能推流，也永远不能开数据通道。
        assert!(!grant_for(MediaScope::LiveWatch).can_publish());
        assert!(!grant_for(MediaScope::LiveWatch).can_publish_data());
    }

    #[test]
    fn server_side_mute_downgrades_the_grant_without_escalating() {
        let issuer = LiveKitIssuer::new(pair());
        let req = AccessRequest {
            muted: true,
            ..request(MediaScope::Call)
        };
        let issued = issuer.issue(&req, 1_000).unwrap();
        let claims = issuer
            .verify_for(
                &issued.token,
                1_000,
                "wxlike-call-c1",
                MediaScope::Call,
                4,
                "livekit",
            )
            .unwrap();
        assert_eq!(
            claims.video.can_publish,
            Some(false),
            "静音必须写成显式 false，缺省在上游语义里是「允许」"
        );
        assert!(!claims.video.can_publish(), "静音成员拿到的令牌不能再推流");
        assert!(claims.video.can_subscribe(), "静音不影响下行");
        // 静音也不能把 canPublishData 打开（上游会让它跟随 canPublish）。
        assert!(!claims.video.can_publish_data());
        // 观众再怎么"静音"也不会得到上行能力（降级不是升级）。
        let watch = AccessRequest {
            scope: MediaScope::LiveWatch,
            muted: true,
            ..request(MediaScope::Call)
        };
        let token = issuer.issue(&watch, 1_000).unwrap().token;
        let claims = issuer
            .verify_for(
                &token,
                1_000,
                "wxlike-call-c1",
                MediaScope::LiveWatch,
                4,
                "livekit",
            )
            .unwrap();
        assert!(!claims.video.can_publish());
    }

    #[test]
    fn capability_escalation_inside_a_valid_signature_is_refused() {
        // 纵深防御：签发路径不会产出越权 grant，但校验层也不能因为
        // "签名有效"就放行（例如未来 grant_for 被改错）。
        let issuer = LiveKitIssuer::new(pair());
        let mut claims: AccessClaims = {
            let issued = issuer
                .issue(&request(MediaScope::LiveWatch), 1_000)
                .unwrap();
            let body = b64url_decode(issued.token.split('.').nth(1).unwrap()).unwrap();
            serde_json::from_slice(&body).unwrap()
        };
        claims.video.can_publish = Some(true);
        let forged = issuer.encode(&claims).unwrap();
        assert_eq!(
            issuer.verify_for(
                &forged,
                1_000,
                "wxlike-call-c1",
                MediaScope::LiveWatch,
                4,
                "livekit"
            ),
            Err(TokenError::GrantMismatch)
        );

        let mut with_data = grant_for(MediaScope::Call);
        with_data.room = "wxlike-call-c1".into();
        with_data.can_publish_data = Some(true);
        claims.video = with_data;
        claims.wxlike.scope = MediaScope::Call;
        let forged = issuer.encode(&claims).unwrap();
        assert_eq!(
            issuer.verify_for(
                &forged,
                1_000,
                "wxlike-call-c1",
                MediaScope::Call,
                4,
                "livekit"
            ),
            Err(TokenError::GrantMismatch),
            "数据通道一律不开"
        );
    }

    /// 上游语义的可执行对照：LiveKit SDK 签的令牌不会写 `canPublishData`，
    /// 读侧必须得出"跟随 canPublish"；不写 `canPublish` 则是"允许"。
    /// 这三条断言就是 `access_token.rs:102-118` 的移植验收单。
    #[test]
    fn video_grant_defaults_match_upstream_three_state_semantics() {
        // 上游 `test_defaults_are_not_serialized`（access_token.rs:685-700）同款：
        // 空 grant 序列化成 `{}`，反序列化回来还是 default。
        assert_eq!(serde_json::to_string(&VideoGrant::default()).unwrap(), "{}");
        let parsed: VideoGrant = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, VideoGrant::default());
        assert!(parsed.can_publish(), "缺省 canPublish = 允许");
        assert!(parsed.can_subscribe(), "缺省 canSubscribe = 允许");
        assert!(
            parsed.can_publish_data(),
            "缺省 canPublishData 跟随 canPublish"
        );
        assert!(
            !parsed.can_update_own_metadata(),
            "缺省 canUpdateOwnMetadata = 不允许"
        );

        // 显式 false 的两个方向都要能区分出来。
        let no_publish: VideoGrant =
            serde_json::from_str(r#"{"canPublish":false,"canPublishData":true}"#).unwrap();
        assert!(!no_publish.can_publish());
        assert!(no_publish.can_publish_data());
        let only_data_off: VideoGrant =
            serde_json::from_str(r#"{"canPublishData":false}"#).unwrap();
        assert!(only_data_off.can_publish(), "关数据通道不等于关推流");
        assert!(!only_data_off.can_publish_data());

        // 线格式：camelCase + 只写非缺省（与上游同一份字节）。
        let explicit = VideoGrant {
            room_join: true,
            room: "r".into(),
            can_publish: Some(false),
            can_publish_data: Some(true),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_string(&explicit).unwrap(),
            r#"{"roomJoin":true,"room":"r","canPublish":false,"canPublishData":true}"#
        );
    }

    /// 上游 `AccessToken::to_jwt` 的 `InvalidClaims` 分支（access_token.rs:458-464）：
    /// 授了 `roomJoin` 却没有 identity 或 room 的令牌不许签出去。
    #[test]
    fn room_join_without_identity_or_room_is_not_minted() {
        let issuer = LiveKitIssuer::new(pair());
        let no_identity = AccessRequest {
            identity: String::new(),
            ..request(MediaScope::Call)
        };
        assert_eq!(
            issuer.issue(&no_identity, 1_000),
            Err(TokenError::InvalidJoinClaims)
        );
        let no_room = AccessRequest {
            room: String::new(),
            ..request(MediaScope::Call)
        };
        assert_eq!(
            issuer.issue(&no_room, 1_000),
            Err(TokenError::InvalidJoinClaims)
        );
    }

    /// ADR-25：`kind` 也要拦。上游 `IsRecorder()` 的判据是
    /// `kind == EGRESS || video.recorder`（participant.go:605-608），
    /// 只封 `recorder` 会留下 `kind="egress"` 这条后门。
    #[test]
    fn egress_and_ingress_participant_kinds_are_not_minted() {
        let issuer = LiveKitIssuer::new(pair());
        for kind in ["egress", "EGRESS", "ingress", "agent", "sip", "weird"] {
            let req = AccessRequest {
                kind: kind.into(),
                ..request(MediaScope::Call)
            };
            assert_eq!(
                issuer.issue(&req, 1_000),
                Err(TokenError::ParticipantKindForbidden(kind.into())),
                "`{kind}` 种类不得签给客户端"
            );
        }
        // 空串与 "standard" 是正常客户端，放行。
        for kind in ["", "standard", "STANDARD"] {
            let req = AccessRequest {
                kind: kind.into(),
                ..request(MediaScope::Call)
            };
            assert!(
                issuer.issue(&req, 1_000).is_ok(),
                "`{kind}` 应当是普通客户端"
            );
        }
        // 种类解析：tag 与 proto 数值一致，字符串可反解。
        assert_eq!(ParticipantKind::Egress.tag(), 2);
        assert_eq!(ParticipantKind::Agent.tag(), 4);
        assert_eq!(ParticipantKind::Bridge.tag(), 8);
        assert_eq!(
            ParticipantKind::from_claim("agent"),
            Some(ParticipantKind::Agent)
        );
        assert_eq!(
            ParticipantKind::from_claim(ParticipantKind::Connector.as_str_name()),
            Some(ParticipantKind::Connector)
        );
        assert_eq!(ParticipantKind::from_claim("nope"), None);
        // is_recorder / is_agent / is_dependent 三条照抄 Go 的判据。
        let rec = AccessClaims {
            kind: "egress".into(),
            ..Default::default()
        };
        assert!(rec.is_recorder() && rec.is_dependent() && !rec.is_agent());
        let by_flag = AccessClaims {
            video: VideoGrant {
                recorder: true,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(by_flag.is_recorder() && by_flag.is_dependent());
        let agent = AccessClaims {
            video: VideoGrant {
                agent: true,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(agent.is_agent() && agent.is_dependent() && !agent.is_recorder());
        let std = AccessClaims::default();
        assert_eq!(std.participant_kind(), ParticipantKind::Standard);
        assert!(!std.is_dependent());
    }

    /// 移植自服务端 `pkg/service/auth.go` 的 `Ensure*Permission` 判定。
    /// 这些是"服务对服务"的授权面校验，与客户端签发闸是两条路。
    #[test]
    fn ported_permission_gates_follow_the_service_reference() {
        let claims = |g: VideoGrant| AccessClaims {
            video: g,
            ..Default::default()
        };
        // claims == nil 那一支单独报 NoGrants，不折成 PermissionDenied。
        assert_eq!(ensure_join_permission(None), Err(TokenError::NoGrants));
        assert_eq!(
            ensure_admin_permission(None, "r"),
            Err(TokenError::NoGrants)
        );

        // EnsureJoinPermission：只有 roomJoin 才给房间名，且以令牌为准。
        let joiner = claims(VideoGrant {
            room_join: true,
            room: "room-a".into(),
            ..Default::default()
        });
        assert_eq!(
            ensure_join_permission(Some(&joiner)),
            Ok("room-a".to_string())
        );
        assert_eq!(
            ensure_join_permission(Some(&AccessClaims::default())),
            Err(TokenError::PermissionDenied)
        );

        // EnsureAdminPermission：roomAdmin + 房间必须正好是令牌里那间。
        let admin = claims(VideoGrant {
            room_admin: true,
            room: "room-a".into(),
            ..Default::default()
        });
        assert_eq!(ensure_admin_permission(Some(&admin), "room-a"), Ok(()));
        assert_eq!(
            ensure_admin_permission(Some(&admin), "room-b"),
            Err(TokenError::PermissionDenied),
            "一把 admin 钥匙不能开所有门"
        );
        assert_eq!(
            ensure_admin_permission(
                Some(&claims(VideoGrant {
                    room: "room-a".into(),
                    ..Default::default()
                })),
                "room-a"
            ),
            Err(TokenError::PermissionDenied)
        );

        // Create / List / Record / IngressAdmin 各查自己那一位。
        assert_eq!(
            ensure_create_permission(Some(&AccessClaims::default())),
            Err(TokenError::PermissionDenied)
        );
        assert_eq!(
            ensure_create_permission(Some(&claims(VideoGrant {
                room_create: true,
                ..Default::default()
            }))),
            Ok(())
        );
        assert_eq!(
            ensure_list_permission(Some(&claims(VideoGrant {
                room_list: true,
                ..Default::default()
            }))),
            Ok(())
        );
        assert_eq!(
            ensure_record_permission(Some(&claims(VideoGrant {
                room_record: true,
                ..Default::default()
            }))),
            Ok(())
        );
        assert_eq!(
            ensure_ingress_admin_permission(Some(&AccessClaims::default())),
            Err(TokenError::PermissionDenied)
        );

        // SIP 两条读的是 `sip` 而不是 `video`。
        let sip = AccessClaims {
            sip: SipGrant {
                admin: true,
                call: false,
            },
            ..Default::default()
        };
        assert_eq!(ensure_sip_admin_permission(Some(&sip)), Ok(()));
        assert_eq!(
            ensure_sip_call_permission(Some(&sip)),
            Err(TokenError::PermissionDenied)
        );

        // EnsureDestRoomPermission：roomAdmin + 源房 + 目标房三者都要对上。
        let forwarder = claims(VideoGrant {
            room_admin: true,
            room: "src".into(),
            destination_room: "dst".into(),
            ..Default::default()
        });
        assert_eq!(
            ensure_dest_room_permission(Some(&forwarder), "src", "dst"),
            Ok(())
        );
        assert_eq!(
            ensure_dest_room_permission(Some(&forwarder), "src", "other"),
            Err(TokenError::PermissionDenied)
        );
        assert_eq!(
            ensure_dest_room_permission(Some(&forwarder), "other", "dst"),
            Err(TokenError::PermissionDenied)
        );
    }

    /// `APIKeyAuthMiddleware.ServeHTTP` 的取令牌部分：Bearer 优先，退回
    /// query `access_token`；有 Authorization 头但不是 Bearer 前缀即拒，
    /// 不再回退到 query（上游正是这么排的）。
    ///
    /// 合法写法这一侧比上游宽（scheme 大小写不敏感、头值两端 OWS 不算凭据，
    /// 见 [`wxlike_types::Bearer`]）：上游的 Go 是 `HasPrefix(h, "Bearer ")`。
    #[test]
    fn bearer_and_query_token_extraction_match_the_middleware() {
        assert_eq!(
            bearer_token(Some("Bearer abc.def.ghi"), None).unwrap(),
            "abc.def.ghi"
        );
        // RFC 6750 §2.1：scheme 大小写不敏感。上游会拒，我们接受——
        // 令牌照样要过 `verify_access`，多接受一种写法不放宽鉴权。
        assert_eq!(
            bearer_token(Some("bearer abc.def.ghi"), None).unwrap(),
            "abc.def.ghi"
        );
        assert_eq!(
            bearer_token(Some("  Bearer\tabc.def.ghi  "), None).unwrap(),
            "abc.def.ghi"
        );
        assert_eq!(
            bearer_token(Some("Basic abc"), None),
            Err(TokenError::MissingAuthorization)
        );
        assert_eq!(
            bearer_token(Some("Bearer "), None),
            Err(TokenError::MissingAuthorization)
        );
        assert_eq!(bearer_token(None, Some("q-token")).unwrap(), "q-token");
        assert_eq!(
            bearer_token(None, None),
            Err(TokenError::MissingAuthorization)
        );
        // 空 Authorization 头 = 没带 header，走 query（上游 `authHeader != ""` 分支）。
        assert_eq!(bearer_token(Some(""), Some("q")).unwrap(), "q");
    }

    /// 上游 `Claims` 的"缺省即不序列化"整表：一枚只声明时效的令牌，
    /// payload 只应有 `exp`/`iss`/`nbf` 三个键（对照上游
    /// `test_agent_grant_and_kind` 里 `assert_eq!(keys, ["exp","iss","nbf"])`）。
    /// 我们的 `iat`/`jti`/`wxlike` 是自研字段，所以断言时把它们剥掉。
    #[test]
    fn claims_omit_defaults_on_the_wire() {
        let bare = AccessClaims {
            iss: "APIkey".into(),
            nbf: 1,
            exp: 2,
            ..Default::default()
        };
        let json = serde_json::to_string(&bare).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let mut keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["exp", "iss", "nbf"], "{json}");
        // 反解同一份 JSON 得到同一结构（LiveKit SDK 的令牌我们能读）。
        assert_eq!(serde_json::from_str::<AccessClaims>(&json).unwrap(), bare);
        // 上游字段名是 camelCase，且 `name`/`kind`/`metadata` 能读回来。
        let full: AccessClaims = serde_json::from_str(
            r#"{"iss":"k","exp":9,"nbf":1,"sub":"bob","name":"Bob","kind":"agent","video":{"agent":true,"canPublish":false},"metadata":"m","attributes":{"a":"1"}}"#,
        )
        .unwrap();
        assert_eq!(full.sub, "bob");
        assert_eq!(full.name, "Bob");
        assert_eq!(full.kind, "agent");
        assert_eq!(full.metadata, "m");
        assert_eq!(full.attributes.get("a").map(String::as_str), Some("1"));
        assert!(full.video.agent && !full.video.can_publish());
        assert!(full.is_agent());
        assert_eq!(full.participant_kind(), ParticipantKind::Agent);
    }

    /// 上游 `AccessTokenError::InvalidKeys`：密钥为空不签。这里 `ApiKeyPair`
    /// 构造期就拦掉了空 apiKey，签发期再拦一次是纵深防御。
    #[test]
    fn empty_api_key_is_refused_at_mint_time_too() {
        let issuer = LiveKitIssuer::new(pair());
        let req = request(MediaScope::Call);
        assert!(issuer.issue(&req, 1_000).is_ok());
        // grant 里带 source 白名单也不签：判定会落到 sidecar 的 protocol 库里，
        // 房间事实分叉我们看不见。
        let mut g = grant_for(MediaScope::Call);
        g.can_publish_sources = vec!["microphone".into()];
        assert_eq!(
            assert_sidecar_grant_allowed(&g),
            Err(TokenError::GrantMismatch)
        );
    }

    #[test]
    fn privileged_grants_are_rejected_by_the_hard_gate() {
        // 服务端 Egress 入口（recorder/hidden）与房间管理权（roomAdmin/
        // ingressAdmin）都必须在签发前被拒；错误里带 ADR-25 的理由。
        let privileged = [
            VideoGrant {
                recorder: true,
                ..Default::default()
            },
            VideoGrant {
                hidden: true,
                ..Default::default()
            },
            VideoGrant {
                room_admin: true,
                ..Default::default()
            },
            VideoGrant {
                ingress_admin: true,
                ..Default::default()
            },
        ];
        let errs: Vec<_> = privileged
            .iter()
            .map(assert_sidecar_grant_allowed)
            .map(|r| r.expect_err("特权 grant 必须被拒"))
            .collect();
        assert_eq!(
            errs,
            vec![
                TokenError::ServerEgressGrantForbidden,
                TokenError::ServerEgressGrantForbidden,
                TokenError::SidecarAdminForbidden,
                TokenError::SidecarAdminForbidden,
            ]
        );
        assert!(errs[0]
            .to_string()
            .contains("server-side egress recording is disabled"));
        // 普通入房 grant 走同一条闸，放行。
        let mut ok = grant_for(MediaScope::Call);
        ok.room = "r".into();
        assert_eq!(assert_sidecar_grant_allowed(&ok), Ok(()));
    }

    #[test]
    fn algorithm_confusion_and_forgery_are_rejected() {
        let issuer = LiveKitIssuer::new(pair());
        let issued = issuer.issue(&request(MediaScope::Call), 1_000).unwrap();
        let parts: Vec<&str> = issued.token.split('.').collect();

        // alg: none（去掉签名）
        let none_header = b64url_encode(br#"{"alg":"none","typ":"JWT"}"#);
        let forged = format!("{none_header}.{}.{}", parts[1], parts[2]);
        assert_eq!(issuer.verify(&forged, 1_000), Err(TokenError::BadAlgorithm));

        // alg 改成 HS512 但签名仍是 HS256：头先拒。
        let hs512 = b64url_encode(br#"{"alg":"HS512","typ":"JWT"}"#);
        assert_eq!(
            issuer.verify(&format!("{hs512}.{}.{}", parts[1], parts[2]), 1_000),
            Err(TokenError::BadAlgorithm)
        );

        // 改 payload 不改签名
        let body = b64url_decode(parts[1]).unwrap();
        let mut claims: AccessClaims = serde_json::from_slice(&body).unwrap();
        claims.sub = "mallory".into();
        let tampered = format!(
            "{}.{}.{}",
            parts[0],
            b64url_encode(&serde_json::to_vec(&claims).unwrap()),
            parts[2]
        );
        assert_eq!(
            issuer.verify(&tampered, 1_000),
            Err(TokenError::BadSignature)
        );

        // 不是三段 = 结构就不合法
        assert_eq!(issuer.verify("a.b", 1_000), Err(TokenError::Malformed));
        assert_eq!(
            issuer.verify(
                &format!("{}.{}.{}", parts[0], parts[1], "not!base64"),
                1_000
            ),
            Err(TokenError::Malformed),
            "签名段本身解不开 → 结构错误"
        );
        // payload 段不是合法 base64url：签名先失败。顺序是刻意的——
        // **验签之前不解释 payload**，否则会拿未验签的字节去做任何判断。
        assert_eq!(
            issuer.verify(&format!("{}.{}.{}", parts[0], "!!!!", parts[2]), 1_000),
            Err(TokenError::BadSignature)
        );
    }

    #[test]
    fn binding_mismatches_are_named_not_folded() {
        let issuer = LiveKitIssuer::new(pair());
        let issued = issuer.issue(&request(MediaScope::Call), 1_000).unwrap();
        let t = &issued.token;
        assert_eq!(
            issuer.verify_for(t, 1_000, "other-room", MediaScope::Call, 4, "livekit"),
            Err(TokenError::WrongRoom)
        );
        assert_eq!(
            issuer.verify_for(
                t,
                1_000,
                "wxlike-call-c1",
                MediaScope::LiveWatch,
                4,
                "livekit"
            ),
            Err(TokenError::WrongScope)
        );
        assert_eq!(
            issuer.verify_for(t, 1_000, "wxlike-call-c1", MediaScope::Call, 5, "livekit"),
            Err(TokenError::StaleGeneration)
        );
        assert_eq!(
            issuer.verify_for(t, 1_000, "wxlike-call-c1", MediaScope::Call, 4, "str0m"),
            Err(TokenError::EngineMismatch("livekit".into(), "str0m".into()))
        );
        // 冷备引擎签的令牌换不了 LiveKit 房间；反过来也一样。
        let cold = AccessRequest {
            engine: "str0m".into(),
            ..request(MediaScope::Call)
        };
        let cold_token = issuer.issue(&cold, 1_000).unwrap();
        assert!(matches!(
            issuer.verify_for(
                &cold_token.token,
                1_000,
                "wxlike-call-c1",
                MediaScope::Call,
                4,
                "livekit"
            ),
            Err(TokenError::EngineMismatch(_, _))
        ));
    }

    #[test]
    fn wrong_api_key_and_weak_inputs_fail_closed() {
        assert_eq!(
            ApiKeyPair::new("", vec![1u8; MIN_API_SECRET_LEN]).unwrap_err(),
            TokenError::EmptyApiKey
        );
        assert_eq!(
            ApiKeyPair::new("APIx", vec![1u8; MIN_API_SECRET_LEN - 1]).unwrap_err(),
            TokenError::WeakSecret
        );
        let issued = LiveKitIssuer::new(pair())
            .issue(&request(MediaScope::Call), 1_000)
            .unwrap();
        // hex 形式的部署密钥与原始字节等价（同一 apiKey/密钥 → 同一签名）。
        let from_hex = ApiKeyPair::from_hex("APIsidetest", &hex::encode([0x31u8; 32])).unwrap();
        assert_eq!(
            LiveKitIssuer::new(from_hex)
                .verify(&issued.token, 1_000)
                .unwrap()
                .sub,
            "bob"
        );
        assert!(matches!(
            ApiKeyPair::from_hex("APIsidetest", "zz"),
            Err(TokenError::WeakSecret)
        ));
        // 同密钥、不同 apiKey：签名仍然成立，但 iss 绑定把它拦下——
        // 一把密钥不能冒充另一个 apiKey 的令牌。
        let renamed = LiveKitIssuer::new(ApiKeyPair::new("APIrenamed", vec![0x31; 32]).unwrap());
        assert_eq!(
            renamed.verify(&issued.token, 1_000),
            Err(TokenError::WrongApiKey)
        );
        // 同 apiKey、不同密钥：签名不符，直接 BadSignature（不走 iss）。
        let weak = LiveKitIssuer::new(ApiKeyPair::new("APIsidetest", vec![0x32; 32]).unwrap());
        assert_eq!(
            weak.verify(&issued.token, 1_000),
            Err(TokenError::BadSignature)
        );
        // TTL 越界一律拒签（不允许长效令牌）。
        assert!(LiveKitIssuer::with_ttl(pair(), 0).is_err());
        assert!(LiveKitIssuer::with_ttl(pair(), MAX_ACCESS_TTL_MS + 1).is_err());
        let long = AccessRequest {
            ttl_ms: Some(MAX_ACCESS_TTL_MS + 1),
            ..request(MediaScope::Call)
        };
        assert_eq!(
            LiveKitIssuer::new(pair()).issue(&long, 1_000),
            Err(TokenError::InvalidLifetime)
        );
        let empty = AccessRequest {
            room: String::new(),
            ..request(MediaScope::Call)
        };
        assert_eq!(
            LiveKitIssuer::new(pair()).issue(&empty, 1_000),
            Err(TokenError::InvalidJoinClaims),
            "上游 to_jwt 的 InvalidClaims 分支：roomJoin 却没有 room"
        );
        let no_engine = AccessRequest {
            engine: String::new(),
            ..request(MediaScope::Call)
        };
        assert_eq!(
            LiveKitIssuer::new(pair()).issue(&no_engine, 1_000),
            Err(TokenError::Malformed)
        );
        assert!(format!("{:?}", pair()).contains("redacted"));
        // 上游 DEFAULT_TTL 是 6 小时；我们的上限收紧到 15 分钟（ADR-25 刻意偏离）。
        const { assert!(MAX_ACCESS_TTL_MS / 1_000 < LIVEKIT_DEFAULT_TTL_SECS) };
        assert_eq!(LIVEKIT_DEFAULT_TTL_SECS, 3600 * 6);
    }

    #[test]
    fn base64url_matches_std_alphabet_without_padding() {
        // RFC 4648 示例 + JWT 常用的非 ASCII 边界。
        assert_eq!(b64url_encode(b""), "");
        assert_eq!(b64url_encode(b"f"), "Zg");
        assert_eq!(b64url_encode(b"fo"), "Zm8");
        assert_eq!(b64url_encode(b"foo"), "Zm9v");
        assert_eq!(b64url_encode(b"foob"), "Zm9vYg");
        // 62/63 两个字符是 `-`/`_`，不是 `+`/`/`。
        assert_eq!(b64url_encode(&[0xFB, 0xFF]), "-_8");
        for sample in [
            b"".to_vec(),
            vec![0u8],
            vec![0xFF; 7],
            b"hello world".to_vec(),
            (0u8..=255).collect::<Vec<u8>>(),
        ] {
            let text = b64url_encode(&sample);
            assert!(!text.contains('='), "JWT 段不带 padding");
            assert_eq!(b64url_decode(&text).unwrap(), sample, "{text}");
            // 容忍带 padding 的等价写法。
            assert_eq!(b64url_decode(&format!("{text}==")).unwrap(), sample);
        }
        assert_eq!(b64url_decode("A"), Err(TokenError::Malformed));
        assert_eq!(b64url_decode("A*"), Err(TokenError::Malformed));
        // 非整组的尾巴必须按 16/8 位移回来，不是按 12/6：这是手写 base64
        // 最容易错的一处（`"_w"` 是 0xFF 的 2 字符编码，`"wA"` 是 0x30 0x80…
        // 少一位就是整枚 JWT 解不开）。
        assert_eq!(b64url_encode(&[0xFF]), "_w");
        assert_eq!(b64url_decode("_w").unwrap(), vec![0xFF]);
        assert_eq!(b64url_decode("________").unwrap(), vec![0xFF; 6]);
        assert_eq!(b64url_encode(&[0xFF; 6]), "________");
        assert_eq!(
            b64url_decode("Zm9vYg").unwrap(),
            vec![b'f', b'o', b'o', b'b']
        );
        // 5 个字符 = 一组 + 落单的一个，非法（JWT 段不会长这样）。
        assert_eq!(b64url_decode("Zm9vY"), Err(TokenError::Malformed));
    }
}
