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

    pub fn wallet_redpacket(&self, amount: i64, count: i64, memo: &str) -> Result<String, String> {
        let reply = self.http().expect_json(
            "POST",
            "/api/wallet/redpacket",
            Some(&serde_json::json!({"amount": amount, "count": count, "memo": memo})),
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
