//! Hub 连接与重发泵：连接/状态、outbox 泵线程与发送成功回写本地库。

use super::*;

impl AppState {
    /// Connects to the QUIC hub with TOFU pinning. `pins_path` is where the
    /// hub certificate fingerprint is remembered between runs.
    /// `token` 是**凭据**，不是 user_id：hub 从它解析身份并回 `HelloAck`
    /// （issue #3）。`Client::user_id` 是服务端给的，不是我们传的。
    pub fn connect_hub(
        &self,
        addr: &str,
        token: &str,
        pins_path: &std::path::Path,
    ) -> Result<String, String> {
        self.record_connect_attempt();
        let sock: std::net::SocketAddr = addr.parse().map_err(|e| format!("bad addr: {e}"))?;
        let client = match wait(Client::connect_verified(
            sock,
            "localhost",
            token,
            "desktop-tauri",
            pins_path,
        )) {
            Ok(client) => client,
            Err(e) => {
                let msg = format!("connect: {e:#}");
                self.record_hub_disconnected(&msg);
                return Err(msg);
            }
        };
        // v3 控制面：建连即声明订阅范围（与 Web/移动端一致），否则连接不进入
        // 任何 scope；随后按本地已见游标逐会话 Resume，补回断线期间的缺口。
        if let Err(e) = wait(client.subscribe(vec!["conv:*".to_string()])) {
            let msg = format!("subscribe: {e:#}");
            self.record_hub_disconnected(&msg);
            return Err(msg);
        }
        let cursors: Vec<(String, u64)> = {
            let guard = self.local.lock().unwrap_or_else(PoisonError::into_inner);
            guard
                .as_ref()
                .and_then(|store| store.conversation_cursors().ok())
                .unwrap_or_default()
        };
        for (conv_id, cursor) in cursors {
            if let Err(e) = wait(client.resume(&conv_id, cursor)) {
                eprintln!("[desktop] resume {conv_id}@{cursor} failed: {e:#}");
            }
        }
        *self.client.lock().unwrap_or_else(PoisonError::into_inner) = Some(client);
        *self.hub_addr.lock().unwrap_or_else(PoisonError::into_inner) = Some(addr.to_string());
        self.record_hub_connected();
        // 重连后立刻唤醒补发泵，不再等下一条 1s 定时器。
        self.wake_outbox_pump();
        Ok(format!("quic {sock} (tofu pinned)"))
    }

    pub fn is_connected(&self) -> bool {
        self.client
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// 切换服务端。**origin 变了就丢弃旧凭据**：token 是某个服务器签发的，
    /// 带到另一台服务器既无效、又可能被对方记录/重放。返回是否真的换过。
    pub fn set_server(&self, base_url: &str) -> bool {
        let next = base_url.trim_end_matches('/');
        let changed = {
            let http = self.http();
            http.base.trim_end_matches('/') != next
        };
        if !changed {
            return false;
        }
        *self.http() = Http::new(next);
        self.clear_persisted_identity();
        true
    }

    /// 后台重发泵：每秒看一次队列。
    ///
    /// 使用 Tauri 的共享 async runtime 定时唤醒；每轮实际发送仍把同步
    /// `outbox.flush_with_limiter` + `wait(client.send(...))` 投到 blocking pool，
    /// 避免阻塞 async worker，也不再为泵常驻一个独立 OS 线程。
    pub fn start_outbox_pump(&self) {
        let Some(outbox) = self.outbox() else {
            return;
        };
        if self
            .outbox_pump
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return; // 已经在跑了
        }
        let client_slot = self.client.clone();
        let local = self.local.clone();
        let secret = self.secret.clone();
        let avalanche = self.avalanche.clone();
        let wake = self.outbox_wake.clone();
        tauri::async_runtime::spawn(async move {
            run_outbox_pump(outbox, client_slot, local, secret, avalanche, wake).await;
        });
    }
}

/// 重发泵的一轮任务：解码 → 发送 → 落本地库。
///
/// 本地防雪崩由 [`wxlike_client_core::outbox_kernel::Outbox::flush_with_limiter`]
/// 在取任务后、调用本函数前统一执行（Deny 映射为 throttled，不累计 attempts），
/// 键用 `conv_id`——同一条命令不同会话互不牵连。
fn flush_outbox_task(
    client: &Client,
    secret: &Arc<Mutex<Option<SecretStore>>>,
    local: &Arc<Mutex<Option<LocalStore>>>,
    task: &wxlike_client_core::outbox_kernel::OutboxTask,
) -> Result<(), wxlike_client_core::outbox_kernel::SendFailure> {
    let (env, echo) = decode_outbox_task(&task.payload)?;
    match wait(client.send(&env)) {
        Ok(()) => {
            persist_local_echo(&env, echo.as_deref(), secret, local);
            Ok(())
        }
        Err(e) => Err(wxlike_client_core::outbox_kernel::SendFailure::retryable(
            format!("{e:#}"),
        )),
    }
}

/// 发送成功后把这条消息补进本地库；撤回/输入态不落历史。
fn persist_local_echo(
    env: &Envelope,
    echo: Option<&str>,
    secret: &Arc<Mutex<Option<SecretStore>>>,
    local: &Arc<Mutex<Option<LocalStore>>>,
) {
    if env.is_recall() || env.is_typing() {
        return;
    }
    let payload = render_event_with(env, secret, echo);
    let guard = local.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(store) = guard.as_ref() {
        let _ = store.append(&payload);
    }
}

/// 把一条已渲染事件补进本地库（没有本地库时静默跳过）。
pub(super) fn append_local_event(
    local: &Arc<Mutex<Option<LocalStore>>>,
    payload: &serde_json::Value,
) {
    let guard = local.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(store) = guard.as_ref() {
        let _ = store.append(payload);
    }
}

/// 重发泵任务主体：在线且有积压时用忙节拍，离线/空队列降到空闲节拍；
/// 入队、手动重试与重连通过 `Notify` 立即唤醒，空队列不再每秒空转。
///
/// 每轮把同步 `outbox.flush_with_limiter` + `wait(client.send(...))` 投到
/// blocking pool，避免阻塞 async worker；节拍与移动端共用
/// [`wxlike_client_core::outbox_kernel::PumpPolicy`]。
async fn run_outbox_pump(
    outbox: Arc<wxlike_client_core::outbox_kernel::Outbox>,
    client_slot: Arc<Mutex<Option<Client>>>,
    local: Arc<Mutex<Option<LocalStore>>>,
    secret: Arc<Mutex<Option<SecretStore>>>,
    avalanche: Arc<wxlike_transport_client::avalanche::Avalanche>,
    wake: Arc<tokio::sync::Notify>,
) {
    use wxlike_client_core::outbox_kernel::{PumpPolicy, FLUSH_BATCH};
    let mut next_sample = std::time::Instant::now();
    let mut wait = std::time::Duration::ZERO;
    loop {
        if !wait.is_zero() {
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = wake.notified() => {}
            }
        }
        let client = client_slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some(client) = client else {
            wait = PumpPolicy::next_tick(false, false);
            continue;
        };
        // 自适应心跳：按策略给的时间点采一次 RTT/存活状态。
        // 收敛结果在**下一次连接**时生效——QUIC 的 TransportConfig 是
        // 连接级不可变的，改不了已建连接的保活间隔。
        if std::time::Instant::now() >= next_sample {
            let interval = client.sample_heartbeat();
            next_sample = std::time::Instant::now() + interval;
        }
        let now = wxlike_core::types::now_ms() as i64;
        // outbox 刷盘是真实发送动作，必须保留；旧 `im-outbox` 旁路事件零订阅
        // （前端入站只听 core://event），0.6.0 双轨清理移除该孤儿发射，
        // 发送统计不再经无订阅的原始事件外发。
        // 单轮批量与移动端共用 `outbox_kernel::FLUSH_BATCH`，避免两端各自维护魔数。
        // 限流在队列侧统一执行：Deny 计 throttled、不烧 attempts、本轮停止。
        let outbox_cycle = outbox.clone();
        let secret_cycle = secret.clone();
        let local_cycle = local.clone();
        let avalanche_cycle = avalanche.clone();
        let flushed = tokio::task::spawn_blocking(move || {
            let report =
                outbox_cycle.flush_with_limiter(now, FLUSH_BATCH, &avalanche_cycle, |task| {
                    flush_outbox_task(&client, &secret_cycle, &local_cycle, task)
                });
            let pending = outbox_cycle
                .pending_count()
                .map(|count| count > 0)
                .unwrap_or(report.is_ok());
            (report, pending)
        })
        .await;
        let has_pending = match flushed {
            Ok((_, pending)) => pending,
            Err(_) => true,
        };
        wait = PumpPolicy::next_tick(true, has_pending);
    }
}
