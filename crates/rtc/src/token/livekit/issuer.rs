//! LiveKit 访问令牌签发器 [`LiveKitIssuer`]：HS256 JWT 编码、TTL 收紧、
//! 签发前校验与验签，以及 [`random_jti`]。
//!
//! 从原 `livekit.rs` 按"令牌签发与验签"职责原样搬来；签名算法、TTL 上限、
//! claim 组装与 `roomJoin ⇒ identity+room` 校验一字未改。

use super::*;

/// LiveKit 访问令牌签发器。克隆代价只是密钥字节；不要写进日志。
#[derive(Clone)]
pub struct LiveKitIssuer {
    pair: ApiKeyPair,
    ttl_ms: u64,
}

impl std::fmt::Debug for LiveKitIssuer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveKitIssuer")
            .field("api_key", &self.pair.api_key())
            .field("ttl_ms", &self.ttl_ms)
            .finish_non_exhaustive()
    }
}

impl LiveKitIssuer {
    pub fn new(pair: ApiKeyPair) -> Self {
        Self {
            pair,
            ttl_ms: DEFAULT_ACCESS_TTL_MS,
        }
    }

    pub fn with_ttl(pair: ApiKeyPair, ttl_ms: u64) -> Result<Self, TokenError> {
        if ttl_ms == 0 || ttl_ms > MAX_ACCESS_TTL_MS {
            return Err(TokenError::InvalidLifetime);
        }
        Ok(Self { pair, ttl_ms })
    }

    pub fn api_key(&self) -> &str {
        self.pair.api_key()
    }

    pub fn ttl_ms(&self) -> u64 {
        self.ttl_ms
    }

    /// 签发一枚入房凭证。能力面**只**由 [`grant_for`] 推导，调用方无权指定
    /// recorder/admin；越权请求在进入 LiveKit 之前就被拒。
    pub fn issue(&self, req: &AccessRequest, now_ms: u64) -> Result<IssuedAccess, TokenError> {
        let ttl_ms = self.check_issue_input(req)?;
        let grant = self.access_grant(req)?;
        let claims = self.access_claims(req, &grant, ttl_ms, now_ms);
        Ok(IssuedAccess {
            token: self.encode(&claims)?,
            room: req.room.clone(),
            identity: req.identity.clone(),
            device: req.device.clone(),
            expires_at_ms: claims.exp.saturating_mul(1_000),
        })
    }

    /// 上游 `AccessToken::to_jwt`（`access_token.rs:452-471`）的前置校验，
    /// 通过则返回本次签发的寿命（毫秒）。
    fn check_issue_input(&self, req: &AccessRequest) -> Result<u64, TokenError> {
        if self.pair.api_key().is_empty() {
            return Err(TokenError::EmptyApiKey);
        }
        if req.engine.is_empty() {
            return Err(TokenError::Malformed);
        }
        // grant_for 恒带 roomJoin，所以这条就是上游那条 `InvalidClaims`。
        if req.room.is_empty() || req.identity.is_empty() {
            return Err(TokenError::InvalidJoinClaims);
        }
        let ttl_ms = match req.ttl_ms {
            Some(0) => return Err(TokenError::InvalidLifetime),
            Some(v) => v,
            None => self.ttl_ms,
        };
        if ttl_ms > MAX_ACCESS_TTL_MS {
            return Err(TokenError::InvalidLifetime);
        }
        Ok(ttl_ms)
    }

    /// 能力面**只**由 [`grant_for`] 推导，调用方无权指定 recorder/admin；
    /// 越权请求在进入 LiveKit 之前就被拒。
    fn access_grant(&self, req: &AccessRequest) -> Result<VideoGrant, TokenError> {
        let mut grant = grant_for(req.scope);
        grant.room = req.room.clone();
        if req.muted {
            // 服务端静音落到能力面：客户端继续发也没人转发。用显式 `Some(false)`
            // 而不是留空——留空在上游语义里是"允许"。
            grant.can_publish = Some(false);
        }
        // 结构性保证：即使 grant_for 以后被改错，这里也不会放过 admin/recorder。
        assert_sidecar_grant_allowed(&grant)?;
        // `kind` 是上游 claims 里真正决定 IsRecorder/IsDependent 的字段，
        // 光封 `video.recorder` 不够（见 `assert_participant_kind_allowed`）。
        assert_participant_kind_allowed(&req.kind)?;
        Ok(grant)
    }

    /// 把请求 + 能力面摊平成一份 JWT claims。
    fn access_claims(
        &self,
        req: &AccessRequest,
        grant: &VideoGrant,
        ttl_ms: u64,
        now_ms: u64,
    ) -> AccessClaims {
        let issued_at_secs = now_ms / 1_000;
        AccessClaims {
            iss: self.pair.api_key().to_string(),
            sub: req.identity.clone(),
            jti: Some(random_jti()),
            iat: issued_at_secs,
            nbf: issued_at_secs,
            // 亚秒 TTL 不能整除截断为 0（否则 exp==iat，令牌签发即过期）；
            // 向上取整并至少给 1 秒（issue #638 P1-8）。
            exp: issued_at_secs.saturating_add(ttl_ms.div_ceil(1_000).max(1)),
            name: req.name.clone(),
            kind: req.kind.clone(),
            video: grant.clone(),
            sip: SipGrant::default(),
            sha256: req.key_fingerprint.clone().unwrap_or_default(),
            metadata: req.metadata.clone(),
            attributes: req.attributes.clone(),
            wxlike: WxlikeClaims {
                call: req.call.clone(),
                device: req.device.clone(),
                scope: req.scope,
                generation: req.generation,
                engine: req.engine.clone(),
            },
        }
    }

    /// 只序列化非缺省 claim（与上游 `Claims` 的 `skip_serializing_if` 同法）。
    /// 一张干净的令牌只会有 `exp`/`iss`/`nbf` 三枚基础 claim，便于和 LiveKit
    /// SDK 产出的字节对照（上游测试 `test_agent_grant_and_kind` 正是这么断言的）。
    ///
    /// 三段都必须是 base64url(`-`/`_`、无 padding)：**头部也一样要编码**。
    /// 早期版本把 `{"alg":"HS256","typ":"JWT"}` 原文拼进去了，看着还是三段、
    /// 实际不是合法 JWT —— LiveKit 侧解不开，我们的 `verify` 也解不开自己签的
    /// 令牌（`{` 不在 base64url 字母表里）。这条由
    /// `issued_token_is_a_real_three_part_jwt` 钉住。
    pub(super) fn encode(&self, claims: &AccessClaims) -> Result<String, TokenError> {
        let header = b"{\"alg\":\"HS256\",\"typ\":\"JWT\"}";
        let body = serde_json::to_vec(claims).map_err(|_| TokenError::Malformed)?;
        let signing_input = format!("{}.{}", b64url_encode(header), b64url_encode(&body));
        let sig = self.pair.sign(signing_input.as_bytes())?;
        Ok(format!("{signing_input}.{}", b64url_encode(&sig)))
    }

    /// 验签 + 验时效 + 验 apiKey。**不做**房间/代次判断——那是 [`Self::verify_for`]。
    ///
    /// 三条校验对应上游 `TokenVerifier::verify`（`access_token.rs:496-511`）：
    /// `validate_exp`、`validate_nbf`、`set_issuer(&[apiKey])`。顺序刻意为
    /// "算法 → 签名 → issuer → 时效"：先验签名再信任何字段，`iss` 才不会被
    /// 未验签的 payload 影响。
    pub fn verify(&self, token: &str, now_ms: u64) -> Result<AccessClaims, TokenError> {
        let parts: Vec<&str> = token.split('.').collect();
        if parts.len() != 3 {
            return Err(TokenError::Malformed);
        }
        let header_bytes = b64url_decode(parts[0])?;
        let header: serde_json::Value =
            serde_json::from_slice(&header_bytes).map_err(|_| TokenError::Malformed)?;
        if header.get("alg").and_then(serde_json::Value::as_str) != Some(LIVEKIT_ALG) {
            // `none`、RS256、或者把 alg 改成 HS512 的降级攻击都在这里断掉。
            return Err(TokenError::BadAlgorithm);
        }
        let signing_input = format!("{}.{}", parts[0], parts[1]);
        let sig = b64url_decode(parts[2])?;
        self.pair.matches(signing_input.as_bytes(), &sig)?;
        let body = b64url_decode(parts[1])?;
        let claims: AccessClaims =
            serde_json::from_slice(&body).map_err(|_| TokenError::Malformed)?;
        if claims.iss != self.pair.api_key() {
            return Err(TokenError::WrongApiKey);
        }
        let now_secs = now_ms / 1_000;
        if claims.exp <= now_secs {
            return Err(TokenError::Expired);
        }
        let skew_secs = CLOCK_SKEW_MS / 1_000;
        if claims.nbf > now_secs.saturating_add(skew_secs) {
            return Err(TokenError::ClockAhead);
        }
        if claims.iat > now_secs.saturating_add(skew_secs) {
            return Err(TokenError::ClockAhead);
        }
        Ok(claims)
    }

    /// 验签之外再绑定房间 / scope / 代次 / 引擎。房间名交给 LiveKit 自己校验，
    /// 这里再校验一次，避免 sidecar 配置漂移后我们仍然放行。
    pub fn verify_for(
        &self,
        token: &str,
        now_ms: u64,
        room: &str,
        scope: MediaScope,
        generation: u64,
        engine: &str,
    ) -> Result<AccessClaims, TokenError> {
        let claims = self.verify(token, now_ms)?;
        if claims.video.room != room {
            return Err(TokenError::WrongRoom);
        }
        if claims.wxlike.scope != scope {
            return Err(TokenError::WrongScope);
        }
        if claims.wxlike.generation != generation {
            return Err(TokenError::StaleGeneration);
        }
        if claims.wxlike.engine != engine {
            return Err(TokenError::EngineMismatch(
                claims.wxlike.engine.clone(),
                engine.to_string(),
            ));
        }
        // ADR-25 特权面在**校验**层再拦一次：签名有效不代表权限有效。
        assert_sidecar_grant_allowed(&claims.video)?;
        assert_participant_kind_allowed(&claims.kind)?;
        // grant 只能等于或**低于** scope 的能力面（静音是降级），任何升级都拒。
        // 这里用取值方法而不是字段本身：LiveKit 自己签的令牌可能不写 `canPublish`，
        // 按上游语义那要当成"允许"来比，否则两边对同一枚令牌结论相反。
        if claims.video.can_publish() && !scope.may_publish() {
            return Err(TokenError::GrantMismatch);
        }
        // 数据通道一律不开：开了就等于给客户端留一条不经审计的旁路。
        if claims.video.can_publish_data() {
            return Err(TokenError::GrantMismatch);
        }
        Ok(claims)
    }
}

fn random_jti() -> String {
    use rand::RngCore as _;
    let mut buf = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}
