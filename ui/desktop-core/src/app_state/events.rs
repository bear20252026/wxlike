//! 入站事件：由共享核心 `client_core::Session` 的事件订阅驱动。
//!
//! 入站信封不再走桌面自建的 QUIC 接收泵；`Session::subscribe` 返回的
//! `EventSubscription` 先把事件幂等落盘到共享 `client.db`，再逐条交付给本模块：
//! 渲染 → 落本地消息镜像 → 经 `core://event` 单通道下发 Webview。

use super::*;

impl AppState {
    /// 启动共享核心事件订阅循环。Session 尚未就绪时后台等待；流结束/失败后
    /// 退避重订阅，断流由连接状态记账（`record_hub_disconnected`）。
    pub fn start_subscription_loop<R: tauri::Runtime>(&self, app: tauri::AppHandle<R>) {
        let session_slot = self.client_core.clone();
        let secret = self.secret.clone();
        let local = self.local.clone();
        tauri::async_runtime::spawn(async move {
            let mut backoff = std::time::Duration::from_secs(1);
            loop {
                let Some(session) = session_slot
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .as_ref()
                    .map(|h| h.session.clone())
                else {
                    // Session 还没打开完成：短等后再探，不阻断登录。
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    continue;
                };
                let mut sub = match session
                    .subscribe(wxlike_types::SubscribeRequest::all())
                    .await
                {
                    Ok(sub) => sub,
                    Err(err) => {
                        eprintln!("[desktop] session subscribe failed: {err}");
                        tokio::time::sleep(backoff).await;
                        backoff = std::cmp::min(backoff * 2, std::time::Duration::from_secs(15));
                        continue;
                    }
                };
                backoff = std::time::Duration::from_secs(1);
                loop {
                    match sub.next().await {
                        Ok(Some(event)) => {
                            let Ok(env) = serde_json::from_value::<Envelope>(event.payload) else {
                                continue;
                            };
                            let me = {
                                let guard = local.lock().unwrap_or_else(PoisonError::into_inner);
                                guard
                                    .as_ref()
                                    .and_then(|store| store.kv_get("account"))
                                    .and_then(|raw| {
                                        serde_json::from_str::<serde_json::Value>(&raw).ok()
                                    })
                                    .and_then(|v| v["user_id"].as_str().map(str::to_string))
                            };
                            let payload = render_event_with(&env, &secret, None);
                            {
                                let guard = local.lock().unwrap_or_else(PoisonError::into_inner);
                                if let Some(store) = guard.as_ref() {
                                    let _ = store.local_messages_append(&payload);
                                }
                            }
                            emit_inbound_event(&app, &env, &payload, me.as_deref());
                        }
                        Ok(None) => break, // 服务端要求换连接：外层重订阅
                        Err(err) => {
                            eprintln!("[desktop] subscription stream ended: {err}");
                            break;
                        }
                    }
                }
            }
        });
    }
}

/// 入站事件的唯一 UI 通道：契约 v1 的 `core://event` 信封桥。
fn emit_inbound_event<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    env: &Envelope,
    payload: &serde_json::Value,
    me: Option<&str>,
) {
    crate::core_bridge::forward_inbound(app, env, payload, me);
}
