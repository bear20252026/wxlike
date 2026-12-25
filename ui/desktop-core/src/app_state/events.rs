//! 入站事件泵：next_event、收包泵线程与事件渲染/下发。

use super::hub::append_local_event;
use super::*;
use wxlike_client_core::ports::EventSource as _;
use wxlike_transport_client::QuicEventSource;

impl AppState {
    /// The next envelope from the hub, as the structured event payload the
    /// frontend renders (`None` when not connected; the live pump in the
    /// running app loops on this, tests call it directly).
    pub async fn next_event(&self) -> Result<Option<serde_json::Value>, String> {
        let Some(client) = self
            .client
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        else {
            return Ok(None);
        };
        let env = client
            .next_envelope()
            .await
            .map_err(|e| format!("recv: {e:#}"))?;
        let payload = self.render_event(&env);
        self.local_append(&payload);
        Ok(Some(payload))
    }

    /// The receiver pump: forwards hub envelopes to the webview through the
    /// single `core://event` bridge (`forward_inbound`).
    pub fn start_recv_pump<R: tauri::Runtime>(
        &self,
        app: tauri::AppHandle<R>,
    ) -> Result<(), String> {
        let Some(client) = self
            .client
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        else {
            return Err("未连接到服务器".into());
        };
        // 代次守卫：新泵起跑即宣告旧泵退场。旧泵在当前 await 返回后自检
        // 退出；它的 Client 已被替换，流本来也会断——入站只走 core://event
        // 单通道，断流状态只由当前代经 record_hub_disconnected 记账。
        let pump_generation = self.pump_generation.clone();
        let generation = pump_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let secret = self.secret.clone();
        let local = self.local.clone();
        // 方向判定需要"我是谁"：连接时问一次控制面；失败不阻断泵
        //（消息方向退化为全部"入站"，多端同步自己的消息时才受影响）。
        let me = self.user_id().ok();
        tauri::async_runtime::spawn(async move {
            recv_pump_loop(client, app, secret, local, me, pump_generation, generation).await;
        });
        Ok(())
    }
}

/// 入站事件的唯一 UI 通道：契约 v1 的 `core://event` 信封桥。
///
/// 旧 `im-in` 原始事件在 0.6.0 双轨清理中删除：前端零订阅（只听
/// `core://event`），`forward_inbound` 已覆盖同一份 payload 的下发。
fn emit_inbound_event<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    env: &Envelope,
    payload: &serde_json::Value,
    me: Option<&str>,
) {
    crate::core_bridge::forward_inbound(app, env, payload, me);
}

/// 这一代泵是否仍是当前泵（重连后旧泵要自己退场）。
fn pump_generation_is_current(generation: &AtomicU64, mine: u64) -> bool {
    generation.load(Ordering::SeqCst) == mine
}

/// 断流时只由当前代做离线状态记账（旧泵已经退场，不该再打扰 UI）。
fn notify_disconnected<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    pump_generation: &AtomicU64,
    generation: u64,
) {
    if !pump_generation_is_current(pump_generation, generation) {
        return;
    }
    // 真实断流记账：app.connection.status 据此报 offline。
    // 旧 `im-down` 旁路事件零订阅，0.6.0 双轨清理删除，离线态只走状态快照。
    if let Some(state) = app.try_state::<AppState>() {
        state.record_hub_disconnected("收包泵读到 hub 断流（next_envelope 失败）");
    }
}

/// 收包泵主体：拉一条信封 → 渲染 → 落本地库 → 经 core://event 发 UI。
async fn recv_pump_loop<R: tauri::Runtime>(
    client: Client,
    app: tauri::AppHandle<R>,
    secret: Arc<Mutex<Option<SecretStore>>>,
    local: Arc<Mutex<Option<LocalStore>>>,
    me: Option<String>,
    pump_generation: Arc<AtomicU64>,
    generation: u64,
) {
    // 入站读取统一走共享 `EventSource`（`QuicEventSource`），与移动/Web 同一
    // 事件映射点；payload 是规范事件里的完整 Envelope JSON。
    let mut source = QuicEventSource::new(client);
    while pump_generation_is_current(&pump_generation, generation) {
        let event = match source.next().await {
            Ok(Some(event)) => event,
            Ok(None) | Err(_) => {
                notify_disconnected(&app, &pump_generation, generation);
                break;
            }
        };
        if !pump_generation_is_current(&pump_generation, generation) {
            break;
        }
        let Ok(env) = serde_json::from_value::<Envelope>(event.payload) else {
            continue;
        };
        // 收到入站信封 = 泵存活，刷新连接状态的最后事件时间。
        if let Some(state) = app.try_state::<AppState>() {
            state.record_hub_activity();
        }
        let payload = render_event_with(&env, &secret, None);
        append_local_event(&local, &payload);
        emit_inbound_event(&app, &env, &payload, me.as_deref());
    }
}
