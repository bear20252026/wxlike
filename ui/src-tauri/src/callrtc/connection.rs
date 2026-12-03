//! 信令中继的最小 HTTP 客户端：POST 一条信令、GET 一批信令。

use wxlike_rtc::signal::Signal;

use super::RelayCfg;

/// 中继的最小客户端：POST 一条信令、GET 一批信令。
pub(super) struct Connection {
    base: String,
    token: String,
}

impl Connection {
    pub(super) fn new(cfg: &RelayCfg) -> Self {
        Self {
            base: cfg.base.trim_end_matches('/').to_string(),
            token: cfg.token.clone(),
        }
    }

    pub(super) fn post(&self, conv: &str, sig: &Signal) -> Result<(), String> {
        let url = format!("{}/api/call/{conv}/signal", self.base);
        let body = serde_json::to_string(sig).map_err(|e| e.to_string())?;
        // ureq 3：`set` → `header`，`send_string` → `send`。
        // 4xx/5xx 不再是错误，所以 409（对方已离开房间，信令没人收）要走
        // Ok 分支自己判。
        let resp = ureq::post(&url)
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/json")
            .send(body.as_str());
        match resp {
            Ok(r) if r.status() == http::StatusCode::CONFLICT => Ok(()),
            Ok(r) if r.status().is_success() => Ok(()),
            Ok(r) => Err(format!("signal post: HTTP {}", r.status().as_u16())),
            Err(err) => Err(err.to_string()),
        }
    }

    pub(super) fn take(&self, conv: &str) -> Result<Vec<Signal>, String> {
        let url = format!("{}/api/call/{conv}/signal", self.base);
        // 204 = 没有待收信令，是正常答案不是错误
        let mut resp = ureq::get(&url)
            .header("Authorization", format!("Bearer {}", self.token))
            .call()
            .map_err(|e| e.to_string())?;
        if resp.status() == http::StatusCode::NO_CONTENT {
            return Ok(Vec::new());
        }
        resp.body_mut()
            .read_json::<Vec<Signal>>()
            .map_err(|e| e.to_string())
    }
}
