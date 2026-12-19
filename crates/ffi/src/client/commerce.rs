//! 资金域 FFI 方法面：钱包余额/流水、转账（prepare→create→accept/reject/get）、
//! 红包（create/claim/get）。
//!
//! # 契约（以 `crates/features/commerce/src/http.rs` 磁盘代码为准）
//!
//! * 统一入口 `POST /api/v1/commerce/actions/{action}`，会话鉴权，actor 只来自令牌；
//! * 金额一律**字符串最小单位（分）**。服务端 `amount` 字段有两种形态：
//!   裸字符串按“元”小数解析（`"3000"` → 3000.00 元，差百倍），对象形态
//!   `{"minor":"3000","currency":"CNY"}` 才是最小单位。因此本层**只发对象形态**；
//! * 错误体只有 `{"error":"LABEL"}`，`Http::expect_json` 拼成 `LABEL (status)`，
//!   本文件把 label 归一化成稳定客户端错误码（见 [`commerce_error`]）。
//!
//! 本文件只做“发请求 + 字段映射 + 错误归一”，不另造余额体系、不做浮点运算。

use serde_json::{json, Value};

use crate::error::{trailing_status, WxlikeError};
use crate::types::{
    FfiRedPacket, FfiRedPacketClaim, FfiRedPacketClaimView, FfiRedPacketDetail, FfiStatementEntry,
    FfiStatementPage, FfiTransfer, FfiTransferDraft, FfiWalletBalance,
};

use super::panic_guard::catch_result;
use super::WxlikeClient;

const ACTIONS_PATH: &str = "/api/v1/commerce/actions";

/// 私有 HTTP 调用（不导出）：只做调用与错误归一。参数含 serde_json::Value，
/// 不能放进 `#[uniffi::export]` 的 impl 块，否则 UniFFI 会尝试为 Value 生成
/// FFI 绑定；因此作为模块内自由函数，由导出方法以 `commerce_action(self, ..)` 调用。
fn commerce_action(
    client: &WxlikeClient,
    action: &str,
    payload: &Value,
) -> Result<Value, WxlikeError> {
    let path = format!("{ACTIONS_PATH}/{action}");
    client
        .http()
        .expect_json("POST", &path, Some(payload))
        .map_err(|raw| commerce_error(&raw))
}

#[uniffi::export]
impl WxlikeClient {
    // ------------------------------------------------------------ 钱包

    /// `balance.get`：本人钱包余额（total/available/locked，字符串分）。
    pub fn wallet_balance(&self) -> Result<FfiWalletBalance, WxlikeError> {
        catch_result(|| {
            let reply = commerce_action(self, "balance.get", &json!({}))?;
            let total = reply.get("total").unwrap_or(&Value::Null);
            let available = reply.get("available").unwrap_or(&Value::Null);
            let locked = reply.get("locked").unwrap_or(&Value::Null);
            Ok(FfiWalletBalance {
                currency: str_field(&reply, "currency"),
                total_cents: money_minor(total),
                available_cents: money_minor(available),
                locked_cents: money_minor(locked),
            })
        })
    }

    /// `statement.page`：本人流水分页。
    ///
    /// `before` 是上一页返回的 `next_cursor`（字符串）；首页传空串。
    /// 服务端请求体 cursor 走 `as_i64`（JSON 数字），这里把字符串转回数字发送。
    pub fn wallet_statement(
        &self,
        before: String,
        limit: i64,
    ) -> Result<FfiStatementPage, WxlikeError> {
        catch_result(|| {
            let limit = limit.clamp(1, 100);
            let mut payload = json!({ "limit": limit });
            let before = before.trim();
            if !before.is_empty() {
                let cursor: i64 = before.parse().map_err(|_| {
                    WxlikeError::invalid(format!("statement cursor 必须是整数，收到 {before:?}"))
                })?;
                payload["cursor"] = json!(cursor);
            }
            let reply = commerce_action(self, "statement.page", &payload)?;
            let items = reply
                .get("items")
                .and_then(Value::as_array)
                .map(|rows| {
                    rows.iter()
                        .map(|row| FfiStatementEntry {
                            entry_id: str_field(row, "entry_id"),
                            journal_id: str_field(row, "journal_id"),
                            amount_cents: money_minor(&row["amount"]),
                            currency: str_field(&row["amount"], "currency"),
                            memo: str_field(row, "memo"),
                            created_at: row["created_at"].as_i64().unwrap_or(0),
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(FfiStatementPage {
                items,
                next_cursor: str_field(&reply, "next_cursor"),
                has_more: reply["has_more"].as_bool().unwrap_or(false),
            })
        })
    }

    // ------------------------------------------------------------ 转账

    /// `transfer.prepare`：无副作用地预演转账，返回带一次性确认令牌的草稿。
    ///
    /// `amount_cents` 必须是纯数字字符串（最小单位分）；`note` 为转账说明
    /// （服务端限制 60 字，超长由服务端 BAD_INPUT 拒绝，客户端先做实时计数）。
    pub fn transfer_prepare(
        &self,
        to_user_id: String,
        amount_cents: String,
        note: String,
    ) -> Result<FfiTransferDraft, WxlikeError> {
        catch_result(|| {
            if to_user_id.trim().is_empty() {
                return Err(WxlikeError::invalid("收款人 user_id 为空"));
            }
            validate_cents(&amount_cents)?;
            let payload = json!({
                "payee_id": to_user_id.trim(),
                "amount": money_object(&amount_cents),
                "memo": note,
            });
            let reply = commerce_action(self, "transfer.prepare", &payload)?;
            let draft = reply
                .get("draft")
                .ok_or_else(|| WxlikeError::unexpected("transfer.prepare 回包缺少 draft 字段"))?;
            Ok(FfiTransferDraft {
                sender_id: str_field(draft, "sender_id"),
                payee_id: str_field(draft, "payee_id"),
                amount_cents: money_minor(&draft["amount"]),
                currency: str_field(&draft["amount"], "currency"),
                memo: str_field(draft, "memo"),
                nonce: str_field(draft, "nonce"),
                expires_at: draft["expires_at"].as_i64().unwrap_or(0),
                confirmation_token: str_field(draft, "confirmation_token"),
            })
        })
    }

    /// `transfer.create`：确认页确认后真正创建转账（创建即冻结发送方余额）。
    ///
    /// `draft` 必须是 [`transfer_prepare`](Self::transfer_prepare) 返回的原草稿，
    /// 不得改写；`idempotency_key` 由客户端生成并在网络失败重试时**复用同一个**，
    /// 服务端按 key+参数摘要去重，不会重复扣款。
    pub fn transfer_create(
        &self,
        draft: FfiTransferDraft,
        confirmation_token: String,
        idempotency_key: String,
    ) -> Result<FfiTransfer, WxlikeError> {
        catch_result(|| {
            if confirmation_token.trim().is_empty() {
                return Err(WxlikeError::invalid("confirmation_token 为空"));
            }
            if idempotency_key.trim().is_empty() {
                return Err(WxlikeError::invalid("idempotency_key 为空"));
            }
            // 草稿原样回传：服务端无草稿存储，令牌 HMAC 绑定这些字段。
            let draft_json = json!({
                "sender_id": draft.sender_id,
                "payee_id": draft.payee_id,
                "amount": { "minor": draft.amount_cents, "currency": draft.currency },
                "memo": draft.memo,
                "nonce": draft.nonce,
                "expires_at": draft.expires_at,
                "confirmation_token": draft.confirmation_token,
            });
            let payload = json!({
                "draft": draft_json,
                "confirmation_token": confirmation_token,
                "idempotency_key": idempotency_key,
            });
            let reply = commerce_action(self, "transfer.create", &payload)?;
            Ok(transfer_from(&reply["transfer"]))
        })
    }

    /// `transfer.accept`：收款人确认收款（仅收款人可调用，重复调用幂等）。
    pub fn transfer_accept(&self, id: String) -> Result<FfiTransfer, WxlikeError> {
        catch_result(|| self.transfer_action("transfer.accept", &id))
    }

    /// `transfer.reject`：收款人拒绝收款（冻结金额退回发送方）。
    pub fn transfer_reject(&self, id: String) -> Result<FfiTransfer, WxlikeError> {
        catch_result(|| self.transfer_action("transfer.reject", &id))
    }

    /// `transfer.get`：查询转账单状态（pending/accepted/rejected/expired）。
    pub fn transfer_get(&self, id: String) -> Result<FfiTransfer, WxlikeError> {
        catch_result(|| self.transfer_action("transfer.get", &id))
    }

    fn transfer_action(&self, action: &str, id: &str) -> Result<FfiTransfer, WxlikeError> {
        if id.trim().is_empty() {
            return Err(WxlikeError::invalid("transfer_id 为空"));
        }
        let reply = commerce_action(self, action, &json!({ "transfer_id": id }))?;
        Ok(transfer_from(&reply["transfer"]))
    }

    // ------------------------------------------------------------ 红包

    /// `redpacket.create`：在会话内发红包（群成员校验由服务端端口执行）。
    ///
    /// `amount_cents` 为总金额（字符串分），`count` 为个数；`blessing` 是祝福语
    /// （服务端字段 `memo`）；`cover_id` 为红包封面 id——**当前服务端不存储/不识别
    /// 封面**，这里仅透传，UI 必须把自定义封面标为 BLOCKED，不得伪造封面能力。
    ///
    /// 幂等键由 FFI 内部按次生成；UI 必须在请求飞行期间锁按钮，避免重复点击。
    pub fn red_packet_create(
        &self,
        conv_id: String,
        amount_cents: String,
        count: i64,
        blessing: String,
        cover_id: String,
    ) -> Result<FfiRedPacket, WxlikeError> {
        catch_result(|| {
            if conv_id.trim().is_empty() {
                return Err(WxlikeError::invalid("conversation_id 为空"));
            }
            validate_cents(&amount_cents)?;
            if !(1..=100).contains(&count) {
                return Err(WxlikeError::invalid("红包个数必须在 1..=100 之间"));
            }
            let payload = json!({
                "conversation_id": conv_id.trim(),
                "amount": money_object(&amount_cents),
                "count": count,
                "memo": blessing,
                "cover_id": cover_id,
                "idempotency_key": new_idempotency_key("rp"),
            });
            let reply = commerce_action(self, "redpacket.create", &payload)?;
            Ok(red_packet_from(&reply))
        })
    }

    /// `redpacket.get`：红包详情（状态 + 领取明细）。
    pub fn red_packet_get(&self, id: String) -> Result<FfiRedPacketDetail, WxlikeError> {
        catch_result(|| {
            if id.trim().is_empty() {
                return Err(WxlikeError::invalid("packet_id 为空"));
            }
            let reply = commerce_action(self, "redpacket.get", &json!({ "packet_id": id }))?;
            // 服务端 redpacket.get 响应是**扁平**结构（packet_id/total/count/status/claims
            // 都在顶层，没有嵌套 packet 对象），与 redpacket.create 同形，仅多 claims。
            Ok(red_packet_detail_from(&reply))
        })
    }

    /// `redpacket.claim`：领取红包。**领取金额只取服务端返回**，客户端不预算、不拆分；
    /// 同一用户重复领取返回首次结果（服务端幂等）。
    pub fn red_packet_claim(&self, id: String) -> Result<FfiRedPacketClaim, WxlikeError> {
        catch_result(|| {
            if id.trim().is_empty() {
                return Err(WxlikeError::invalid("packet_id 为空"));
            }
            let reply = commerce_action(self, "redpacket.claim", &json!({ "packet_id": id }))?;
            Ok(FfiRedPacketClaim {
                packet_id: str_field(&reply, "packet_id"),
                amount_cents: money_minor(&reply["amount"]),
                currency: str_field(&reply["amount"], "currency"),
                claimed_at: reply["claimed_at"].as_i64().unwrap_or(0),
            })
        })
    }
}

// ---------------------------------------------------------------- 映射辅助

fn transfer_from(v: &Value) -> FfiTransfer {
    FfiTransfer {
        transfer_id: str_field(v, "transfer_id"),
        sender_id: str_field(v, "sender_id"),
        payee_id: str_field(v, "payee_id"),
        amount_cents: money_minor(&v["amount"]),
        currency: str_field(&v["amount"], "currency"),
        memo: str_field(v, "memo"),
        status: str_field(v, "status"),
        expires_at: v["expires_at"].as_i64().unwrap_or(0),
    }
}

fn red_packet_from(v: &Value) -> FfiRedPacket {
    FfiRedPacket {
        packet_id: str_field(v, "packet_id"),
        // 兼容包3 新增的 FfiRedPacket.sender_id（服务端权威下发）；缺失时 str_field 回落空串。
        sender_id: str_field(v, "sender_id"),
        total_cents: money_minor(&v["total"]),
        currency: str_field(&v["total"], "currency"),
        count: v["count"].as_i64().unwrap_or(0),
        status: str_field(v, "status"),
        expires_at: v["expires_at"].as_i64().unwrap_or(0),
    }
}

/// `redpacket.get` 扁平响应 → 详情（红包单 + claims）。
/// 服务端响应顶层即 packet 字段，**没有** `packet` 嵌套键。
fn red_packet_detail_from(v: &Value) -> FfiRedPacketDetail {
    let packet = red_packet_from(v);
    let claims = v
        .get("claims")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|c| FfiRedPacketClaimView {
                    user_id: str_field(c, "user_id"),
                    amount_cents: money_minor(&c["amount"]),
                    currency: str_field(&c["amount"], "currency"),
                    claimed_at: c["claimed_at"].as_i64().unwrap_or(0),
                })
                .collect()
        })
        .unwrap_or_default();
    FfiRedPacketDetail { packet, claims }
}

/// 从 `{"minor":"3000","currency":"CNY"}` 形态取最小单位字符串；
/// 兼容服务端偶发返回数字 minor 的情况。
fn money_minor(v: &Value) -> String {
    match v.get("minor") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn str_field(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// 构造服务端最小单位金额对象（**绝不发裸字符串**，避免被按元解析差百倍）。
fn money_object(cents: &str) -> Value {
    json!({ "minor": cents, "currency": "CNY" })
}

/// 金额入参校验：非空、纯 ASCII 数字、可解析为 i64。不做浮点。
fn validate_cents(cents: &str) -> Result<(), WxlikeError> {
    let trimmed = cents.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(WxlikeError::invalid(format!(
            "金额必须是纯数字最小单位字符串（分），收到 {cents:?}"
        )));
    }
    trimmed
        .parse::<i64>()
        .map(|_| ())
        .map_err(|_| WxlikeError::invalid(format!("金额超出 i64 范围：{cents}")))
}

/// 进程内单调幂等键（红包 create 未在方法签名暴露 key，由 FFI 生成）。
fn new_idempotency_key(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{prefix}-{ms}-{n}")
}

/// 把 commerce 调用的字符串错误归一为可区分错误码。
///
/// 服务端错误体只有 `{"error":"LABEL"}`，`expect_json` 拼成 `LABEL (status)`。
/// 传输层错误（无状态码且命中网络特征）仍归 [`WxlikeError::Network`]，UI 可重试。
pub(crate) fn commerce_error(raw: &str) -> WxlikeError {
    if trailing_status(raw).is_none() && crate::error::classify(raw).retryable() {
        return WxlikeError::network(raw);
    }
    let label = raw
        .split([' ', '[', '('])
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    let code = match label.as_str() {
        "INSUFFICIENT_FUNDS" => "INSUFFICIENT_FUNDS",
        // 403：转账非收款人 / 红包非群成员 / 后台面闸门，UI 统一按“无权限/非收款人”。
        "FORBIDDEN" => "NOT_PAYEE",
        "NOT_FOUND" => "NOT_FOUND",
        // 409：幂等冲突 / 重复回放 / 红包已领完（claim 上下文由 UI 再用 get 裁定）。
        "IDEMPOTENCY_CONFLICT" | "REPLAY" | "CONFLICT" => "DUPLICATE",
        "AMOUNT_TOO_LARGE" | "BAD_INPUT" => "INVALID_AMOUNT",
        "PROVIDER_NOT_CONFIGURED" => "NOT_CONFIGURED",
        "EXPIRED" => "EXPIRED",
        "MEMBERSHIP_UNAVAILABLE" => "MEMBERSHIP_UNAVAILABLE",
        "UNAUTHORIZED" | "INVALID_SIGNATURE" => "UNAUTHORIZED",
        "PROVIDER_TIMEOUT" => "PROVIDER_TIMEOUT",
        "PROVIDER_UNAVAILABLE" | "PROVIDER_REJECTED" => "PROVIDER_UNAVAILABLE",
        "RATE_LIMITED" => "RATE_LIMITED",
        _ => "COMMERCE_ERROR",
    };
    WxlikeError::Commerce {
        code: code.to_string(),
        detail: raw.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commerce_labels_map_to_distinguishable_codes() {
        let cases = [
            ("INSUFFICIENT_FUNDS (409)", "INSUFFICIENT_FUNDS"),
            ("FORBIDDEN (403)", "NOT_PAYEE"),
            ("NOT_FOUND (404)", "NOT_FOUND"),
            ("IDEMPOTENCY_CONFLICT (409)", "DUPLICATE"),
            ("REPLAY (409)", "DUPLICATE"),
            ("CONFLICT (409)", "DUPLICATE"),
            ("AMOUNT_TOO_LARGE (400)", "INVALID_AMOUNT"),
            ("BAD_INPUT (400)", "INVALID_AMOUNT"),
            ("PROVIDER_NOT_CONFIGURED (502)", "NOT_CONFIGURED"),
            ("EXPIRED (410)", "EXPIRED"),
            ("MEMBERSHIP_UNAVAILABLE (502)", "MEMBERSHIP_UNAVAILABLE"),
            ("UNAUTHORIZED (401)", "UNAUTHORIZED"),
            ("PROVIDER_TIMEOUT (504)", "PROVIDER_TIMEOUT"),
        ];
        for (raw, expected) in cases {
            match commerce_error(raw) {
                WxlikeError::Commerce { code, .. } => {
                    assert_eq!(code, expected, "raw={raw}");
                }
                other => panic!("期望 Commerce，得到 {other:?}（raw={raw}）"),
            }
        }
    }

    #[test]
    fn transport_failure_stays_network_for_retry() {
        let err =
            commerce_error("POST /api/v1/commerce/actions/transfer.create: Connection refused");
        assert!(matches!(err, WxlikeError::Network { .. }), "{err:?}");
        assert!(err.retryable());
    }

    #[test]
    fn unknown_label_becomes_generic_commerce_code_not_fake_success() {
        let err = commerce_error("WEIRD_NEW_LABEL (500)");
        match err {
            WxlikeError::Commerce { code, .. } => assert_eq!(code, "COMMERCE_ERROR"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn cents_validation_rejects_float_and_garbage() {
        assert!(validate_cents("3000").is_ok());
        assert!(validate_cents("0").is_ok());
        for bad in ["30.00", "30.0", "-1", "", "12a", "  ", "1.00"] {
            assert!(validate_cents(bad).is_err(), "应拒绝 {bad:?}");
        }
    }

    #[test]
    fn money_object_uses_minor_shape_not_bare_string() {
        let v = money_object("3000");
        assert_eq!(v["minor"], "3000");
        assert_eq!(v["currency"], "CNY");
        assert!(v["minor"].is_string());
    }

    #[test]
    fn transfer_and_redpacket_mapping_read_server_fields() {
        let t = json!({
            "transfer_id": "t1", "sender_id": "a", "payee_id": "b",
            "amount": {"minor": "3000", "currency": "CNY"},
            "memo": "午饭", "status": "pending", "expires_at": 123
        });
        let mapped = transfer_from(&t);
        assert_eq!(mapped.transfer_id, "t1");
        assert_eq!(mapped.amount_cents, "3000");
        assert_eq!(mapped.status, "pending");

        let rp = json!({
            "packet_id": "r1", "total": {"minor": "1000", "currency": "CNY"},
            "count": 2, "status": "open", "expires_at": 456
        });
        let mapped = red_packet_from(&rp);
        assert_eq!(mapped.packet_id, "r1");
        assert_eq!(mapped.total_cents, "1000");
        assert_eq!(mapped.count, 2);
    }

    #[test]
    fn red_packet_get_reads_flat_response_not_nested_packet() {
        // 服务端 redpacket.get 顶层即 packet 字段 + claims（见 commerce/src/http.rs）。
        let flat = json!({
            "packet_id": "r9",
            "total": {"minor": "5000", "currency": "CNY"},
            "count": 3,
            "status": "open",
            "cover_id": "default",
            "expires_at": 789,
            "claims": [
                {"user_id": "u1", "amount": {"minor": "1000", "currency": "CNY"}, "claimed_at": 111},
                {"user_id": "u2", "amount": {"minor": "2000", "currency": "CNY"}, "claimed_at": 222}
            ]
        });
        let detail = red_packet_detail_from(&flat);
        assert_eq!(detail.packet.packet_id, "r9");
        assert_eq!(detail.packet.total_cents, "5000");
        assert_eq!(detail.packet.count, 3);
        assert_eq!(detail.claims.len(), 2);
        assert_eq!(detail.claims[0].user_id, "u1");
        assert_eq!(detail.claims[0].amount_cents, "1000");
        assert_eq!(detail.claims[1].amount_cents, "2000");

        // 缺 claims 时为空列表，不报错。
        let no_claims = red_packet_detail_from(
            &json!({"packet_id": "r10", "total": {"minor": "1", "currency": "CNY"}, "count": 1, "status": "open"}),
        );
        assert!(no_claims.claims.is_empty());
        assert_eq!(no_claims.packet.packet_id, "r10");
    }
}
