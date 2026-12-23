//! 本地消息库：打开/就绪/历史/追加、TTL 清理与定时清理。

use super::*;

impl AppState {
    /// Opens (or creates) the client-side SQLite message store. Called once
    /// at app start with the app-data path; tests pass a temp path.
    pub fn local_open(&self, path: &std::path::Path) -> Result<(), String> {
        let store = LocalStore::open(path).map_err(|e| format!("local db: {e:#}"))?;
        // 发送队列与本地消息库**同一个文件**、各自一条连接（WAL + busy_timeout）。
        // 放同一文件是为了"一条消息要么在库里、要么在队列里"，备份/迁移不用管两处。
        let outbox = wxlike_client_core::outbox_kernel::Outbox::open(Some(&path.to_string_lossy()))
            .map_err(|e| format!("outbox: {e:#}"))?;
        // 自适应心跳：按网络指纹存收敛结果，放在库文件同目录。
        // 桌面端拿不到"WiFi 还是 4G"，所以用 `WXLIKE_NET_KIND` 显式指定，
        // 不指定就是 unknown（按最保守的 15 秒起步，收敛后自动变长）。
        let hb_dir = path.parent().map(std::path::Path::to_path_buf);
        let _ = wxlike_transport_client::heartbeat::Heartbeat::init(
            wxlike_transport_client::heartbeat::NetProfile::from_env(),
            wxlike_transport_client::heartbeat::store_in(hb_dir.as_deref()),
        );
        // 重启后离线也要能继续清理：TTL 与开关一起落在本地库。
        // 同时恢复 secret_convs：旧实现只恢复 TTL，内存开关为空，发送闸门
        // 缓存未命中后遇网络抖动/5xx 会 fail-open 放行明文（issue #634 P0-2）。
        let persisted = store.load_secret_settings().unwrap_or_default();
        *self.outbox.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(outbox));
        *self.local.lock().unwrap_or_else(PoisonError::into_inner) = Some(store);
        {
            let mut convs = self
                .secret_convs
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let mut ttls = self
                .secret_ttls
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for (conv, (enabled, ttl)) in persisted {
                convs.insert(conv.clone(), enabled);
                ttls.insert(conv, ttl);
            }
        }
        if let Some(dir) = path.parent() {
            *self.data_dir.lock().unwrap_or_else(PoisonError::into_inner) = Some(dir.to_path_buf());
        }
        self.start_ttl_purge();
        Ok(())
    }

    pub fn local_ready(&self) -> bool {
        self.local
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// Newest-first local page for a conversation (`before_seq = 0` = latest),
    /// shaped exactly like the hub event payload so the frontend merges both
    /// with one code path.
    pub fn local_history(
        &self,
        conv_id: &str,
        before_seq: i64,
        limit: usize,
    ) -> Result<serde_json::Value, String> {
        // local 守卫只在读页的块内持有：后面的 conv_ttl_ms 缓存未命中时会
        // 走 secret_state → cache_secret_conv → 再锁 local——守卫不先放，
        // 同线程二次加锁就是死锁（重启后首次打开会话必现，审计 R5 实锤）。
        let rows = {
            let guard = self.local.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(store) = guard.as_ref() else {
                return Ok(serde_json::json!({"messages": [], "next_before_seq": null}));
            };
            store
                .page(conv_id, before_seq, limit)
                .map_err(|e| format!("local page: {e:#}"))?
        };
        let ttl = self.conv_ttl_ms(conv_id)?;
        let now = wxlike_core::types::now_ms();
        // 翻页游标必须按 TTL 过滤**前**的原始页判定：store.page 取满 limit
        // 就说明库里还有更旧的消息，哪怕这一页里有到期消息被滤掉，也不能
        // 误判成"到底了"——否则更旧的未到期消息会被静默丢弃（R5 #73）。
        let next = rows.last().map(|r| r.seq).filter(|_| rows.len() == limit);
        let rows: Vec<_> = rows
            .into_iter()
            .filter(|r| !expired(r.to_json().get("sent_at_ms"), ttl, now))
            .collect();
        // 消失消息：到期的那条不再出现在本地历史里（issue #15）。删除动作
        // 由本地库自己的清理负责，这里先保证"看不见"——界面上的承诺是
        // "到点消失"，不是"到点仍在但灰掉"。
        let messages: Vec<serde_json::Value> = rows.iter().map(|r| r.to_json()).collect();
        Ok(serde_json::json!({ "messages": messages, "next_before_seq": next }))
    }

    /// Persists one event payload (called by the pump for every inbound
    /// envelope and by the senders for their own echoes).
    pub fn local_append(&self, payload: &serde_json::Value) {
        let guard = self.local.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(store) = guard.as_ref() {
            if let Err(err) = store.append(payload) {
                eprintln!("[local-db] append failed: {err:#}");
            }
        }
    }

    /// 按缓存里的 TTL 清掉本地库中已到期的行。返回删除条数。
    pub(crate) fn purge_expired_local(&self) -> usize {
        let cached: Vec<(String, u64)> = self
            .secret_ttls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(conv, ttl)| (conv.clone(), *ttl))
            .collect();
        // #685：TTL>0 过滤统一走共享内核纯策略（0=明确不消失，不进 purge）。
        let ttls = wxlike_client_core::e2ee::select_purge_ttls(&cached);
        if ttls.is_empty() {
            return 0;
        }
        let local = self.local.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(store) = local.as_ref() else {
            return 0;
        };
        store
            .purge_expired(&ttls, wxlike_core::types::now_ms())
            .unwrap_or(0)
    }

    /// 本地清除定时器：每 30 秒扫一次。服务端只兜底补发/检索，
    /// 已经落到本机的消息必须由客户端自己按 sent_at + ttl 删掉（#15）。
    pub(crate) fn start_ttl_purge(&self) {
        const PURGE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);
        if self.ttl_purge_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let local = self.local.clone();
        let ttls = self.secret_ttls.clone();
        let _ = std::thread::Builder::new()
            .name("wxlike-ttl-purge".into())
            .spawn(move || loop {
                std::thread::sleep(PURGE_INTERVAL);
                let cached: Vec<(String, u64)> = {
                    let guard = ttls.lock().unwrap_or_else(PoisonError::into_inner);
                    guard
                        .iter()
                        .map(|(conv, ttl)| (conv.clone(), *ttl))
                        .collect()
                };
                // #685：TTL>0 过滤与 purge_expired_local 共用内核策略。
                let map = wxlike_client_core::e2ee::select_purge_ttls(&cached);
                if map.is_empty() {
                    continue;
                }
                let guard = local.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(store) = guard.as_ref() {
                    let _ = store.purge_expired(&map, wxlike_core::types::now_ms());
                }
            });
    }

    /// 备份导入后重开本地库与发送队列（同一文件，两条连接一起换）。
    pub fn reopen_local(&self, path: &std::path::Path) -> Result<(), String> {
        let store = LocalStore::open(path).map_err(|e| format!("local db: {e:#}"))?;
        let outbox = wxlike_client_core::outbox_kernel::Outbox::open(Some(&path.to_string_lossy()))
            .map_err(|e| format!("outbox: {e:#}"))?;
        *self.outbox.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(outbox));
        *self.local.lock().unwrap_or_else(PoisonError::into_inner) = Some(store);
        Ok(())
    }
}
