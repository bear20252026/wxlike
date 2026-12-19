//! 钱包：余额、转账、红包发放与领取。

use super::*;

impl AppState {
    pub fn wallet_balance(&self) -> Result<i64, String> {
        let v = self
            .http()
            .expect_json("GET", "/api/wallet/balance", None)?;
        Ok(v["balance"].as_i64().unwrap_or(0))
    }

    pub fn wallet_transfer(
        &self,
        to_uid: &str,
        amount: i64,
        memo: &str,
        idempotency_key: &str,
    ) -> Result<String, String> {
        if idempotency_key.trim().is_empty() {
            return Err("wallet.transfer 需要 idempotency_key".into());
        }
        let reply = self.http().post_idempotent(
            "/api/wallet/transfer",
            &serde_json::json!({"to_uid": to_uid, "amount": amount, "memo": memo}),
            idempotency_key,
        )?;
        Ok(reply["transfer_id"]
            .as_str()
            .unwrap_or_default()
            .to_string())
    }

    pub fn wallet_redpacket(
        &self,
        amount: i64,
        count: i64,
        memo: &str,
        conv_id: Option<&str>,
    ) -> Result<String, String> {
        // #636 P1：领取侧已关闭无会话回退包的第三方领取，桌面发红包必须携带
        // 真实会话 id，否则对方领取会 403。`None` 仅保留给历史调用方/冻结路径。
        let reply = self.http().expect_json(
            "POST",
            "/api/wallet/redpacket",
            Some(&serde_json::json!({
                "amount": amount,
                "count": count,
                "memo": memo,
                "conv_id": conv_id,
            })),
        )?;
        Ok(reply["redpacket_id"]
            .as_str()
            .unwrap_or_default()
            .to_string())
    }

    pub fn wallet_claim(&self, redpacket_id: &str) -> Result<i64, String> {
        let v = self.http().expect_json(
            "POST",
            &format!("/api/wallet/redpacket/{redpacket_id}/claim"),
            None,
        )?;
        Ok(v["amount"].as_i64().unwrap_or(0))
    }
}
