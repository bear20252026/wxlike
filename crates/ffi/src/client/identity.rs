//! 身份与登录面：连接/在线状态、推送 token、短信挑战与扫码登录。
//!
//! 由 `client/mod.rs` 按职责机械拆出；方法签名、`#[uniffi::export]` 与导出面不变。

use super::panic_guard::{catch_or, catch_result};
use super::refresh::SessionMutation;
use super::*;

/// 仅当字符串 trim 后非空时，把它作为 JSON 字符串字段写入 body；空串/纯空白跳过。
/// 集中各登录/扫码方法里重复的 `if !x.trim().is_empty() { body["k"] = ... }`，
/// 避免每个可选字段都在方法体内贡献一个分支计数。
fn put_optional_str(body: &mut Value, key: &str, value: &str) {
    if let Some(obj) = body.as_object_mut() {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            obj.insert(key.to_string(), json!(trimmed));
        }
    }
}

#[uniffi::export]
impl WxlikeClient {
    /// 验证 token、确认"我是谁"、开始补发离线期间攒下的消息。
    ///
    /// 实时到达由 `start_realtime`（`wxlike-transport-client` 的 WS 长连接，
    /// 经既有 `EventSink` 回调推送 `realtime.message`）承担；离线兜底仍由
    /// 推送（B4）+ `history`/`unread` 拉取与 outbox 补发负责。FFI 不链接服务端栈。
    ///
    /// 连不上时返回 `Err(Network)` **并且**把状态置为离线：调用方既要看到失败原因，
    /// 也要能在顶栏显示"离线"。
    pub fn connect(&self) -> Result<LiveInfo, WxlikeError> {
        catch_result(|| {
            if self.token().is_none() {
                return Err(WxlikeError::unauthorized(
                    "还没有登录：先 register 或 login",
                ));
            }
            // me.info 在锁外发 HTTP；先捕获会话代数。回执回来后若期间发生
            // login/logout/set_token/clear_token（都会 bump epoch），旧回执必须丢弃，
            // 避免在 logout 的 cache.wipe 之后把旧 user_id 写回 DB/内存而复活已登出会话。
            // refresh 写回不 bump epoch，正常续期轮换 access 不会误杀本围栏。
            let epoch_before = self.session_epoch.load(Ordering::SeqCst);
            match self.executor().run("me.info", &json!({})) {
                Ok(me) => {
                    let user_id = me["user_id"].as_str().unwrap_or_default().to_string();
                    if user_id.is_empty() {
                        self.set_online(false);
                        return Err(WxlikeError::unexpected("/api/me 里没有 user_id"));
                    }
                    // 与所有会话变更入口（commit_session_change）互斥：在 gate 内复核
                    // epoch/凭证仍属于本次 connect，再原子提交 my_id 内存 + user_id meta + 在线。
                    let _gate = self.refresh.gate_lock();
                    if self.session_epoch.load(Ordering::SeqCst) != epoch_before
                        || self.token().is_none()
                    {
                        return Err(WxlikeError::unauthorized(
                            "connect 期间会话已变更（登录/登出/换 token），丢弃过期 me.info 回执",
                        ));
                    }
                    self.set_my_id(&user_id)?;
                    self.set_online(true);
                    // 补发走 HTTP + send_lock，必须在释放 gate 后进行，避免持 gate 跨网络。
                    drop(_gate);
                    // 离线期间攒下的先补一轮，不等 30 秒的空闲节拍
                    self.flush_outbox()?;
                    self.live_info()
                }
                Err(err) => {
                    let classified = classify(&err);
                    if classified.retryable() {
                        self.set_online(false);
                    }
                    Err(classified)
                }
            }
        })
    }

    /// 主动断开：只停"在线"，不清凭据。补发线程转入空闲节拍。
    pub fn disconnect(&self) {
        // 无 Result 方法：panic 也不得跨 FFI，降级为 no-op（在线状态保持原值）。
        catch_or(
            || {
                self.set_online(false);
            },
            (),
        );
    }

    pub fn live_info(&self) -> Result<LiveInfo, WxlikeError> {
        catch_result(|| {
            let state = if self.token().is_none() {
                LiveState::SignedOut
            } else if self.online.load(Ordering::SeqCst) {
                LiveState::Online
            } else {
                LiveState::Offline
            };
            Ok(LiveInfo {
                state,
                user_id: self.my_id(),
                server: self.base.clone(),
                pending: i64::from(
                    self.outbox
                        .pending_count()
                        .map_err(|e| WxlikeError::unexpected(e.to_string()))?,
                ),
                pump_error: self
                    .pump_error
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone(),
            })
        })
    }

    // ---------------------------------------------------------------- 读

    /// 注册（或替换）这个设备的推送 token。
    ///
    /// 服务端路由是 `POST /api/devices`（按 `(user, platform)` 唯一，重复注册替换
    /// 旧 token），不在命令 catalog 里——它是设备自己的事，不是一条 agent 能力。
    pub fn register_push_token(&self, platform: String, token: String) -> Result<(), WxlikeError> {
        catch_result(|| {
            if token.trim().is_empty() {
                return Err(WxlikeError::unexpected("推送 token 是空的"));
            }
            self.http()
                .expect_empty(
                    "POST",
                    "/api/devices",
                    Some(&json!({ "platform": platform, "device_token": token })),
                )
                .map_err(|err| classify(&err))
        })
    }

    // ---------------------------------------------------------------- 发送

    /// `identity.login.challenge`：请求短信登录挑战。
    ///
    /// 入参形状按 `contracts/domains/identity/contract.json` 的 `challenge`
    /// （`phone`/`purpose` 必填，`default_cc`/`device_id` 可选）。
    ///
    /// **路由待服务端对齐**：identity 服务端路由由另一代理挂载，当前 client
    /// catalog 无 identity 动作；这里按契约在 ffi 层用 `Http::expect_json` 发
    /// 真实 POST 到暂定路径 `/api/v1/identity/login/challenge`。路由/信封/回包
    /// 字段以服务端挂载结果为准（见 README 与汇报"待服务端对齐"）；未挂载时
    /// 运行时得到真实 404/405/网络错误，绝不返回假 challenge_id。
    pub fn identity_login_challenge(
        &self,
        phone: String,
        purpose: String,
        device_id: String,
        default_cc: String,
    ) -> Result<FfiSmsChallenge, WxlikeError> {
        catch_result(|| {
            let phone = phone.trim().to_string();
            if phone.is_empty() {
                return Err(WxlikeError::invalid("phone 为空"));
            }
            let purpose = if purpose.trim().is_empty() {
                "login".to_string()
            } else {
                purpose.trim().to_string()
            };
            if !matches!(purpose.as_str(), "login" | "bind_phone" | "reset") {
                return Err(WxlikeError::invalid(
                    "purpose 必须是 login / bind_phone / reset",
                ));
            }
            let mut body = json!({ "phone": phone, "purpose": purpose });
            put_optional_str(&mut body, "device_id", &device_id);
            put_optional_str(&mut body, "default_cc", &default_cc);
            let reply = self
                .http()
                .expect_json("POST", IDENTITY_CHALLENGE_PATH, Some(&body))
                .map_err(|err| classify(&err))?;
            let data = identity_data(&reply)?;
            map_sms_challenge(&data, "")
        })
    }

    /// `identity.login.verify`：校验短信验证码并建立会话。
    ///
    /// 契约入参 `challenge_id` + 6 位数字 `code`；`consents_json` 为移动端收集的
    /// 协议同意记录数组（可选，序列化为 `consents` 字段）。成功回包按契约
    /// `$defs.grant` 取 `access_token/refresh_token/expires_at/audience`，
    /// 拿到 token 后由 Rust 写入本地凭据（与 `login()` 同口径），Dart 全程不碰 token。
    /// 成功但缺 `access_token` 时明确报错，不伪造登录态。
    pub fn identity_login_verify(
        &self,
        challenge_id: String,
        code: String,
        consents_json: String,
        idempotency_key: String,
    ) -> Result<SessionInfo, WxlikeError> {
        catch_result(|| {
            if challenge_id.trim().is_empty() {
                return Err(WxlikeError::invalid("challenge_id 为空"));
            }
            if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
                return Err(WxlikeError::invalid("code 必须是 6 位数字"));
            }
            let mut body = json!({ "challenge_id": challenge_id, "code": code });
            if !consents_json.trim().is_empty() {
                let consents: Value = serde_json::from_str(consents_json.trim()).map_err(|e| {
                    WxlikeError::invalid(format!("consents_json 不是合法 JSON: {e}"))
                })?;
                body["consents"] = consents;
            }
            put_optional_str(&mut body, "idempotency_key", &idempotency_key);
            let reply = self
                .http()
                .expect_json("POST", IDENTITY_VERIFY_PATH, Some(&body))
                .map_err(|err| classify(&err))?;
            let data = identity_data(&reply)?;
            let token = data["access_token"]
                .as_str()
                .or_else(|| data["token"].as_str())
                .unwrap_or_default();
            if token.is_empty() {
                return Err(WxlikeError::unexpected(
                    "identity.login.verify 成功但未返回 access_token；不伪造登录态",
                ));
            }
            // 短信验证回包与 QR 兑换同口径携带 refresh_token（服务端 identity_mount 签发）。
            // 只捕获进进程内存字段（P0-2 不落 SQLite），壳侧登录后经 session_refresh_token
            // 取走并加密落 AndroidKeyStore；缺失时按空串处理（壳侧如实诊断，不伪造续期）。
            let refresh_token = data["refresh_token"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let user_id = data["user_id"]
                .as_str()
                .or_else(|| data["uid"].as_str())
                .unwrap_or_default()
                .to_string();
            // 短信 verify 回包带 expires_at（毫秒）；捕获进内存供壳侧过期判定（与 QR 同范式）。
            let expires_at = data["expires_at"].as_i64().unwrap_or(0);
            // 统一状态机：gate 内 epoch+1、中止在途 refresh、原子完成 user_id 持久化与
            // access/refresh/expires/my_id 内存写。短信可能不回 user_id（None 表示不动 my_id 槽）。
            // issue #514 P0-2：token / refresh_token / expires_at 只留进程内存字段，不写 SQLite meta。
            self.commit_session_change(SessionMutation::Login {
                access: token.to_string(),
                refresh: if refresh_token.is_empty() {
                    None
                } else {
                    Some(refresh_token)
                },
                expires_at_ms: if expires_at > 0 {
                    Some(expires_at)
                } else {
                    None
                },
                user_id: if user_id.is_empty() {
                    None
                } else {
                    Some(user_id.clone())
                },
            })?;
            Ok(SessionInfo {
                user_id,
                server: self.base.clone(),
                signed_in: true,
            })
        })
    }

    /// `identity.login.resend`：重发短信验证码。
    ///
    /// 契约 `identity-v1` **没有独立 resend 命令**（只有 challenge/verify）。
    /// 这里按"用同一 purpose 重新发起 challenge，并带上原 `challenge_id` 关联"
    /// 实现，路径暂定 `/api/v1/identity/login/resend`；若服务端选择复用
    /// `identity.login.challenge`，挂载时把本方法的路径/body 对齐即可。
    pub fn identity_login_resend(
        &self,
        challenge_id: String,
        phone: String,
        purpose: String,
        device_id: String,
        default_cc: String,
    ) -> Result<FfiSmsChallenge, WxlikeError> {
        catch_result(|| {
            if challenge_id.trim().is_empty() {
                return Err(WxlikeError::invalid("challenge_id 为空"));
            }
            let purpose = if purpose.trim().is_empty() {
                "login".to_string()
            } else {
                purpose.trim().to_string()
            };
            let mut body = json!({ "challenge_id": challenge_id, "purpose": purpose });
            put_optional_str(&mut body, "phone", &phone);
            put_optional_str(&mut body, "device_id", &device_id);
            put_optional_str(&mut body, "default_cc", &default_cc);
            let reply = self
                .http()
                .expect_json("POST", IDENTITY_RESEND_PATH, Some(&body))
                .map_err(|err| classify(&err))?;
            let data = identity_data(&reply)?;
            map_sms_challenge(&data, &challenge_id)
        })
    }

    // ---------------------------------------------------------------- 扫码登录（PKCE 流）
    //
    // 冻结契约：docs/plan/identity.md 第 7 节。手机端既可作为"出码发起端"
    // （create→bind→poll→exchange），也可作为"扫码批准端"（scan→approve/reject）。
    // 所有方法都真发 HTTP；服务端未挂载/返回 QR_* 错误时经 classify 上抛，
    // 绝不返回假票、假 token 或假登录态。

    /// `POST /api/qr/login`（公开）：建票，回 `qr_id/secret/expires_at/poll_interval_ms/
    /// `verifier_required/bind_endpoint`。429 `QR_RATE_LIMITED` 经 classify 上抛。
    pub fn qr_login_create(
        &self,
        device_id: String,
        platform: String,
        label: String,
    ) -> Result<FfiQrTicket, WxlikeError> {
        catch_result(|| {
            let mut body = json!({});
            let device_id = device_id.trim();
            let platform = platform.trim();
            let label = label.trim();
            put_optional_str(&mut body, "device_id", device_id);
            put_optional_str(&mut body, "platform", platform);
            put_optional_str(&mut body, "label", label);
            let reply = self
                .http()
                .expect_json("POST", QR_LOGIN_CREATE_PATH, Some(&body))
                .map_err(|err| classify(&err))?;
            let qr_id = reply["qr_id"].as_str().unwrap_or_default().to_string();
            let secret = reply["secret"].as_str().unwrap_or_default().to_string();
            if qr_id.is_empty() || secret.is_empty() {
                return Err(WxlikeError::unexpected(
                    "qr_login_create 响应缺少 qr_id/secret；不伪造票",
                ));
            }
            Ok(FfiQrTicket {
                qr_id,
                secret,
                expires_at: reply["expires_at"].as_i64().unwrap_or(0),
                poll_interval_ms: reply["poll_interval_ms"].as_i64().unwrap_or(2000).max(200),
                verifier_required: reply["verifier_required"].as_bool().unwrap_or(true),
                bind_endpoint: reply["bind_endpoint"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                raw_json: reply.to_string(),
            })
        })
    }

    /// `POST /api/qr/login/{id}/bind`（公开，发起端未登录）：凭建票返回的一次性 `secret`
    /// 与本地生成的 PKCE `verifier` 一起做持有证明，并提交设备信息。
    ///
    /// 契约（identity.md §7 鉴权总表 + 7.7）：
    /// - 成功 `{bound:true, already_bound:bool}`；同 secret+verifier 重复 bind 幂等返回
    ///   `already_bound=true`（不重复写、不报错），Dart 据此直接进入轮询；
    /// - 错误：401 `QR_SECRET_INVALID`（secret 不匹配）、401 `QR_VERIFIER_INVALID`、
    ///   404 `QR_NOT_FOUND`、409 `QR_ALREADY_CONSUMED`、409 `QR_BIND_CONFLICT`（异 verifier）、
    ///   410 `QR_EXPIRED`，均经 `classify` 上抛，不伪造绑定成功。
    /// - `secret` 缺失时在本地直接报 `QR_SECRET_REQUIRED`，不发必然 401 的请求。
    pub fn qr_login_bind(
        &self,
        qr_id: String,
        secret: String,
        verifier: String,
        device_id: String,
        platform: String,
        label: String,
    ) -> Result<FfiQrDecision, WxlikeError> {
        catch_result(|| {
            let id = qr_id.trim();
            if !valid_qr_id(id) {
                return Err(WxlikeError::invalid("qr_id 非法（1–128 位字母数字/_/-）"));
            }
            let secret = secret.trim();
            if secret.is_empty() {
                return Err(WxlikeError::invalid(
                    "QR_SECRET_REQUIRED: bind 缺少建票返回的一次性 secret，不发请求",
                ));
            }
            if !valid_pkce_verifier(&verifier) {
                return Err(WxlikeError::invalid(
                    "PKCE verifier 非法（43–128 位 [A-Za-z0-9-._~]）",
                ));
            }
            if !valid_device_id(&device_id) {
                return Err(WxlikeError::invalid(
                    "device_id 非法（8–64 位 [A-Za-z0-9-_]）",
                ));
            }
            if !valid_qr_platform(&platform) {
                return Err(WxlikeError::invalid(
                    "platform 必须是 ios/android/desktop/web",
                ));
            }
            let mut body = json!({
                "secret": secret,
                "verifier": verifier.trim(),
                "device_id": device_id.trim(),
                "platform": platform.trim(),
            });
            put_optional_str(&mut body, "label", &label);
            let path = format!("{QR_LOGIN_PREFIX}/{id}/bind");
            let reply = self
                .http()
                .expect_json("POST", &path, Some(&body))
                .map_err(|err| classify(&err))?;
            Ok(FfiQrDecision {
                ok: reply["bound"]
                    .as_bool()
                    .or_else(|| reply["ok"].as_bool())
                    .unwrap_or(true),
                already_bound: reply["already_bound"].as_bool().unwrap_or(false),
                raw_json: reply.to_string(),
            })
        })
    }

    /// `POST /api/qr/login/scan`（公开，secret 即能力凭据）：手机扫码上报。
    pub fn qr_login_scan(&self, secret: String) -> Result<FfiQrScanResult, WxlikeError> {
        catch_result(|| {
            let secret = secret.trim();
            if secret.is_empty() {
                return Err(WxlikeError::invalid("secret 为空"));
            }
            let body = json!({ "secret": secret });
            let reply = self
                .http()
                .expect_json("POST", QR_LOGIN_SCAN_PATH, Some(&body))
                .map_err(|err| classify(&err))?;
            Ok(FfiQrScanResult {
                challenge_id: reply["challenge_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                platform: reply["platform"].as_str().unwrap_or_default().to_string(),
                label: reply["label"].as_str().unwrap_or_default().to_string(),
                ip_hint: reply["ip_hint"].as_str().unwrap_or_default().to_string(),
                raw_json: reply.to_string(),
            })
        })
    }

    /// `POST /api/qr/login/{id}/approve`（手机端会话鉴权）：本机确认登录。
    pub fn qr_login_approve(&self, qr_id: String) -> Result<FfiQrDecision, WxlikeError> {
        catch_result(|| self.qr_login_decide(qr_id, true))
    }

    /// `POST /api/qr/login/{id}/reject`（手机端会话鉴权）：本机拒绝登录。
    pub fn qr_login_reject(&self, qr_id: String) -> Result<FfiQrDecision, WxlikeError> {
        catch_result(|| self.qr_login_decide(qr_id, false))
    }

    fn qr_login_decide(&self, qr_id: String, approve: bool) -> Result<FfiQrDecision, WxlikeError> {
        let id = qr_id.trim();
        if !valid_qr_id(id) {
            return Err(WxlikeError::invalid("qr_id 非法（1–128 位字母数字/_/-）"));
        }
        let action = if approve { "approve" } else { "reject" };
        let path = format!("{QR_LOGIN_PREFIX}/{id}/{action}");
        let reply = self
            .http()
            .expect_json("POST", &path, Some(&json!({})))
            .map_err(|err| classify(&err))?;
        Ok(FfiQrDecision {
            ok: reply["ok"].as_bool().unwrap_or(true),
            already_bound: false,
            raw_json: reply.to_string(),
        })
    }

    /// `GET /api/qr/login/{id}?verifier=`（公开，PKCE 校验在域内）：轮询状态。
    ///
    /// 状态串原样透传；409 `QR_ALREADY_CONSUMED`/`QR_NOT_CONFIRMED`、410 `QR_EXPIRED`、
    /// 401 `QR_VERIFIER_INVALID`、404 `QR_NOT_FOUND` 经 classify 上抛，Dart 按码分支。
    pub fn qr_login_poll(&self, qr_id: String, verifier: String) -> Result<FfiQrPoll, WxlikeError> {
        catch_result(|| {
            let id = qr_id.trim();
            if !valid_qr_id(id) {
                return Err(WxlikeError::invalid("qr_id 非法（1–128 位字母数字/_/-）"));
            }
            if !valid_pkce_verifier(&verifier) {
                return Err(WxlikeError::invalid(
                    "PKCE verifier 非法（43–128 位 [A-Za-z0-9-._~]）",
                ));
            }
            // verifier 字符集全是 URL 非保留字符，可直接拼 query。
            let path = format!("{QR_LOGIN_PREFIX}/{id}?verifier={}", verifier.trim());
            let reply = self
                .http()
                .expect_json("GET", &path, None)
                .map_err(|err| classify(&err))?;
            let state = reply["state"].as_str().unwrap_or_default().to_string();
            if state.is_empty() {
                return Err(WxlikeError::unexpected(
                    "qr_login_poll 响应缺少 state；不臆造轮询状态",
                ));
            }
            Ok(FfiQrPoll {
                state,
                raw_json: reply.to_string(),
            })
        })
    }

    /// `POST /api/qr/login/{id}/exchange`（公开，PKCE verifier 即能力凭据）：
    /// 一次性兑换平台 session pair。成功后由 Rust 写入与短信 verify 同一条凭据存储。
    pub fn qr_login_exchange(
        &self,
        qr_id: String,
        verifier: String,
        device_id: String,
        platform: String,
        user_agent: String,
    ) -> Result<FfiQrExchangeResult, WxlikeError> {
        catch_result(|| {
            let id = qr_id.trim();
            if !valid_qr_id(id) {
                return Err(WxlikeError::invalid("qr_id 非法（1–128 位字母数字/_/-）"));
            }
            if !valid_pkce_verifier(&verifier) {
                return Err(WxlikeError::invalid(
                    "PKCE verifier 非法（43–128 位 [A-Za-z0-9-._~]）",
                ));
            }
            let mut body = json!({ "verifier": verifier.trim() });
            put_optional_str(&mut body, "device_id", &device_id);
            put_optional_str(&mut body, "platform", &platform);
            put_optional_str(&mut body, "user_agent", &user_agent);
            let path = format!("{QR_LOGIN_PREFIX}/{id}/exchange");
            let reply = self
                .http()
                .expect_json("POST", &path, Some(&body))
                .map_err(|err| classify(&err))?;

            let access_token = reply["access_token"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if access_token.is_empty() {
                return Err(WxlikeError::unexpected(
                    "qr_login_exchange 成功但未返回 access_token；不伪造登录态",
                ));
            }
            let refresh_token = reply["refresh_token"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let user_id = reply["user_id"].as_str().unwrap_or_default().to_string();
            let session = SessionInfo {
                user_id: user_id.clone(),
                server: self.base.clone(),
                signed_in: true,
            };
            let expires_at = reply["expires_at"].as_i64().unwrap_or(0);
            // 与 identity_login_verify 完全同一条凭据处理：统一状态机在 refresh.gate
            // 临界区内原子提交（epoch+1、中止在途 refresh、写 access/refresh/expires/my_id、置在线），
            // 只留进程内存，不写 SQLite meta（P0-2）。refresh_token 同时要原样返回给
            // FfiQrExchangeResult，这里 clone 进内存槽。
            self.commit_session_change(SessionMutation::Login {
                access: access_token.clone(),
                refresh: if refresh_token.is_empty() {
                    None
                } else {
                    Some(refresh_token.clone())
                },
                expires_at_ms: if expires_at > 0 {
                    Some(expires_at)
                } else {
                    None
                },
                user_id: if user_id.is_empty() {
                    None
                } else {
                    Some(user_id.clone())
                },
            })?;

            Ok(FfiQrExchangeResult {
                session,
                access_token,
                refresh_token,
                expires_at: reply["expires_at"].as_i64().unwrap_or(0),
                audience: reply["audience"].as_str().unwrap_or_default().to_string(),
                user_id,
                sid: reply["sid"].as_str().unwrap_or_default().to_string(),
                raw_json: reply.to_string(),
            })
        })
    }
}
