use super::*;

// support 碎片 7/7（第四轮新增）：core 事件流跨重启持久化。
//
// 复用 AppState 持有的同一个 `SqliteStore`（client.db，见共享核心
// store 的 core_event_journal / core_cursor_watermark 两张表），不另起连接。
// 本文件只放桥侧编排：scope 解析、emit 后异步落盘、重启按持久游标真补发、
// 换服务器/退出/换号清水位、开库时的保留策略清理与 event_seq 抬升。
// 由 support.inc 在 support_subscribe.inc 之后 include（Replay 类型可见）。

/// 每个 (scope, stream) 最多保留的事件条数（超出按 seq 删最旧）。
///
/// 理由：桌面桥事件都是 UI 投影增量，内存环形日志只留 512 条（JOURNAL_CAP）；
/// 持久层为跨重启补发留更多余量，但单服务器 2000 条 × 约 1KB ≈ 2MB，
/// 足以覆盖一次重启/刷新后的漏事件，又不会让 client.db 无限膨胀。
pub const CORE_JOURNAL_KEEP_EVENTS: usize = 2000;
/// 事件最长保留时间窗口：7 天（毫秒）。超过的事件行在开库清理时删除。
///
/// 理由：事件流只服务于"断线/重启后补最近的投影增量"，超过 7 天的增量早已被
/// 服务端列表/消息分页覆盖，留着只会占盘并让重启补发窗口失真。
pub const CORE_JOURNAL_MAX_AGE_MS: i64 = 7 * 24 * 3600 * 1000;

/// 持久化 scope key 编码（第六轮冻结）：`server_base_url + "\n" + account_user_id`；
/// 账号未知（未登录/投影缺失/空串）时账号段固定为 `"-"`。
/// 事件流按"服务器 × 账号"隔离；账号列 = 首个换行之后的全部字符（见 store.rs）。
pub fn persist_scope_key(server_base: &str, account_user_id: Option<&str>) -> String {
    let account = account_user_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .unwrap_or("-");
    format!("{server_base}\n{account}")
}

/// 当前持久化 scope：当前控制面基址（归一化后）× 当前账号，与清理端同源。
/// AppState 尚未托管（单测 mock runtime）时服务器退化为固定 "local"；CoreState 缺失时
/// 账号段为 "-"。此时没有打开本地库，落盘会被跳过（persisted=false）。
pub fn persist_scope<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> String {
    let server = app
        .try_state::<AppState>()
        .map(|s| s.http_base())
        .unwrap_or_else(|| "local".to_string());
    let account = app
        .try_state::<CoreState>()
        .and_then(|c| c.account_user_id());
    persist_scope_key(&server, account.as_deref())
}

/// emit_core 之后异步落盘：不阻塞事件派发。
///
/// - 写线程只持有 `Arc<Mutex<Option<Arc<SqliteStore>>>>`（Clone），实际写由 SqliteStore
///   内部 Mutex 串行；事件行 INSERT OR IGNORE 幂等，水位 MAX 单调 upsert，
///   并发乱序完成也不会让游标回退。
/// - 失败记账到 CoreState.persist_health/persist_failures，订阅回执据此报
///   `persisted:false`，绝不静默丢。
pub fn persist_event_async<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    seq: u64,
    envelope: Value,
) {
    let scope = persist_scope(app);
    let Some(state) = app.try_state::<AppState>() else {
        return; // 无 AppState（单测 mock）：不持久化
    };
    let local = state.local_arc();
    let event_id = envelope
        .get("event_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    // 从信封 cursor 里取 epoch（仅诊断用；重启补发以 scope+seq 为准）。
    let epoch = envelope
        .get("cursor")
        .and_then(|c| c.get("cursor"))
        .and_then(Value::as_str)
        .and_then(|c| c.rsplit_once(':').map(|(e, _)| e.to_string()))
        .unwrap_or_default();
    let app2 = app.clone();
    std::thread::spawn(move || {
        let now = wxlike_core::types::now_ms() as i64;
        let guard = local.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(store) = guard.as_ref() else {
            if let Some(core) = app2.try_state::<CoreState>() {
                core.record_persist_failure();
            }
            return;
        };
        match store.core_event_append(
            &scope,
            EVENT_STREAM_ID,
            seq,
            &event_id,
            &envelope.to_string(),
            now,
            &epoch,
        ) {
            Ok(()) => {
                if let Some(core) = app2.try_state::<CoreState>() {
                    core.record_persist_ok();
                }
            }
            Err(e) => {
                eprintln!("[core-persist] 事件落盘失败 seq={seq}: {e:#}");
                if let Some(core) = app2.try_state::<CoreState>() {
                    core.record_persist_failure();
                }
            }
        }
    });
}

/// 换服务器：清掉指定 scope key（旧服务器与新服务器 × 当前账号都清，杜绝跨服务器/跨账号混用）。
pub fn clear_persisted_scope<R: tauri::Runtime>(app: &tauri::AppHandle<R>, scope: &str) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let local = state.local_arc();
    let guard = local.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(store) = guard.as_ref() {
        if let Err(e) = store.core_scope_clear(scope) {
            eprintln!(
                "[core-persist] 清 scope={} 持久水位失败：{e:#}",
                scope.replace('\n', "|")
            );
        }
    }
}

/// 退出登录 / 换号：清该账号在所有服务器上的 scope（会话边界）。
/// 账号未知（未登录/内存投影已清）时退化为全清，避免残留；`security.lock` 不调用本函数
/// ——锁不是会话边界，锁内事件流仍要可续。
pub fn clear_account_persisted_scopes<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    account_user_id: Option<&str>,
) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let local = state.local_arc();
    let guard = local.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(store) = guard.as_ref() else {
        return;
    };
    let account = account_user_id.map(str::trim).filter(|id| !id.is_empty());
    let result = match account {
        Some(acct) => store.core_account_scopes_clear(acct),
        None => store.core_all_scopes_clear(),
    };
    match result {
        Ok((watermarks, events, scopes)) => {
            eprintln!(
                "[core-persist] 会话边界清理完成：account={} watermarks={watermarks} events={events} scopes={scopes}",
                account.unwrap_or("-")
            );
        }
        Err(e) => eprintln!("[core-persist] 会话边界清持久水位失败：{e:#}"),
    }
}

/// 第七轮 A1：登录成功拿到 user_id 后、任何 `core_subscribe`/重启补发之前，把匿名 scope
/// （`server\n-`）的 journal/水位合并进账号 scope（`server\n<account>`）。
///
/// 只在 server 与账号都已知、本地库已打开时跑；本地库未打开 → 跳过并 eprintln（不是错误回执）。
/// 迁移失败不阻断登录，但必须 eprintln 并累加 persist failure。幂等：重复调用移动 0 行。
pub fn migrate_anonymous_scope_after_login(
    state: &AppState,
    core: &CoreState,
    account_user_id: &str,
) {
    let server = state.http_base();
    let local = state.local_arc();
    let guard = local.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(store) = guard.as_ref() else {
        eprintln!(
            "[core-persist] 匿名水位迁移跳过：本地库未打开（server={server} account={account_user_id}）"
        );
        return;
    };
    let old_scope = persist_scope_key(&server, None);
    let new_scope = persist_scope_key(&server, Some(account_user_id));
    match store.core_migrate_anonymous_scope(&old_scope, &new_scope) {
        Ok((events, watermarks)) => {
            if events + watermarks > 0 {
                eprintln!(
                    "[core-persist] 匿名水位已迁移到账号 scope：server={server} account={account_user_id} events={events} watermarks={watermarks}"
                );
            }
        }
        Err(e) => {
            eprintln!(
                "[core-persist] 匿名水位迁移失败（不阻断登录）：server={server} account={account_user_id}：{e:#}"
            );
            core.record_persist_failure();
        }
    }
}

/// `app.connection.watermark.clear` 的桥侧编排：按 scope 清持久水位并返回删除条数。
///
/// - `current`：清"当前服务器 × 当前账号"这一个精确 key（[`persist_scope_key`]），scopes=1；
///   回执 server=当前基址、account=当前账号（未知 null）。
/// - `all`：清全部 scope（等价登出/换号的会话边界行为），server/account=null，scopes=真实数。
/// 持久层未打开 / 写失败一律返回 NOT_IMPLEMENTED 明确错误，绝不回 `cleared:false` 假装成功。
pub fn clear_watermarks_for_request(
    state: &AppState,
    account_user_id: Option<&str>,
    scope_mode: &str,
) -> Result<Value, BridgeError> {
    let local = state.local_arc();
    let guard = local.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(store) = guard.as_ref() else {
        return Err(BridgeError::NotImpl(
            "持久层不可用，水位未清理（本地库未打开）".into(),
        ));
    };
    match scope_mode {
        "all" => {
            let (watermarks, events, scopes) = store
                .core_all_scopes_clear()
                .map_err(|e| BridgeError::NotImpl(format!("持久层写入失败，水位未清理：{e}")))?;
            Ok(json!({
                "cleared": true,
                "scope": "all",
                "server": Value::Null,
                "account": Value::Null,
                "watermarks": watermarks,
                "events": events,
                "scopes": scopes,
            }))
        }
        "account" => {
            // 第七轮 A2：清该账号在所有 server 上的 scope（账号列精确匹配，严禁 LIKE）。
            let account = account_user_id.ok_or_else(|| {
                BridgeError::Validation(
                    "scope=account 需要账号 id（params.account 缺失且当前未登录）".into(),
                )
            })?;
            let (watermarks, events, scopes) = store
                .core_account_scopes_clear(account)
                .map_err(|e| BridgeError::NotImpl(format!("持久层写入失败，水位未清理：{e}")))?;
            Ok(json!({
                "cleared": true,
                "scope": "account",
                "server": Value::Null,
                "account": account,
                "watermarks": watermarks,
                "events": events,
                "scopes": scopes,
            }))
        }
        "current" => {
            let server = state.http_base();
            let key = persist_scope_key(&server, account_user_id);
            let (watermarks, events) = store
                .core_scope_clear(&key)
                .map_err(|e| BridgeError::NotImpl(format!("持久层写入失败，水位未清理：{e}")))?;
            Ok(json!({
                "cleared": true,
                "scope": "current",
                "server": server,
                "account": account_user_id,
                "watermarks": watermarks,
                "events": events,
                "scopes": 1,
            }))
        }
        other => Err(BridgeError::Validation(format!(
            "scope 只支持 current/all/account，收到：{other}"
        ))),
    }
}

/// 进程重启后按持久游标真补发。
///
/// 决策表（与 docs/plan/desktop-bridge-rust.md 第四轮一致）：
/// - 本地库打不开 / 水位或事件查询报错（损坏）→ `journal_lost`，persisted=false，不假装续上；
/// - 持久层健康但该 scope 无水位（换服务器清过 / 首次升级）→ `stream_reset`，让前端重拉投影；
/// - 游标 seq > 持久水位 → `cursor_ahead`；
/// - 游标早于现存最旧事件（被条数/时间清理）→ `retention_expired`，仍补发保留窗口内的尾部；
/// - 正常 → 从 SQLite 取 `seq > cursor` 的**原始信封**逐条 `app.emit`，不重新生成 id/游标。
pub fn persisted_resume<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    core: &CoreState,
    scope: &str,
    seq: u64,
    head: u64,
) -> Replay {
    use tauri::Emitter as _;
    // AppState 未托管（仅 mock/无头单测的 boot() 只 manage CoreState）：持久化子系统
    // 根本没接线，沿用第三轮诚实口径 stream_reset（内存 journal 随进程消失），
    // 不把测试环境误报成"持久层损坏"。真实应用在 lib.rs 始终 manage AppState。
    let Some(state) = app.try_state::<AppState>() else {
        return Replay::missing(head, "stream_reset");
    };
    let local = state.local_arc();
    let guard = local.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(store) = guard.as_ref() else {
        // 真实应用已托管 AppState，但本地库槽为空（未开库 / 开库失败）= 持久层缺失，
        // 按契约报 journal_lost，绝不假装续上。
        return Replay::missing(head, "journal_lost");
    };

    let watermark = match store.core_watermark_get(scope, EVENT_STREAM_ID) {
        Ok(v) => v,
        Err(_) => return Replay::missing(head, "journal_lost"),
    };
    let Some((_epoch, persisted_head)) = watermark else {
        return Replay::missing(head, "stream_reset");
    };
    if seq > persisted_head {
        return Replay::missing(persisted_head, "cursor_ahead");
    }

    let rows = match store.core_events_since(scope, EVENT_STREAM_ID, seq, CORE_JOURNAL_KEEP_EVENTS)
    {
        Ok(rows) => rows,
        Err(_) => return Replay::missing(persisted_head, "journal_lost"),
    };
    let oldest = store
        .core_journal_oldest_seq(scope, EVENT_STREAM_ID)
        .ok()
        .flatten();

    let mut replay = Replay {
        gap: None,
        count: 0,
        from: seq,
        to: persisted_head,
        head: persisted_head,
        persisted: true,
    };
    if let Some(oldest_seq) = oldest {
        if seq < oldest_seq {
            replay.gap = Some("retention_expired");
        }
    }
    for (event_seq, envelope_json) in &rows {
        // 直接反序列化当初落盘的信封并原样重发：event_id/cursor 都保持原值。
        if let Ok(envelope) = serde_json::from_str::<Value>(envelope_json) {
            let _ = app.emit("core://event", envelope);
            replay.count += 1;
            replay.to = *event_seq;
        }
    }
    // 水位在游标之前却一条事件都没取到（全被保留策略清掉）：如实报保留过期。
    if replay.count == 0 && persisted_head > seq {
        replay.gap = Some("retention_expired");
    }
    let _ = core;
    replay
}

/// 本地库首次打开（登录/restore 的 ensure_local）后的维护：
/// 1) 把进程内 event_seq 抬到全 scope 持久水位之上，避免重启后 seq 从 1 重新数、
///    与旧行主键冲突导致新事件被 INSERT OR IGNORE 丢弃；
/// 2) 按条数 + 时间窗口清理当前 scope 的旧事件（**不动水位表**）。
pub fn after_local_open_maintenance<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let Some(core) = app.try_state::<CoreState>() else {
        return;
    };
    // 第六轮：保留清理也用"当前服务器 × 当前账号"的完整 key，与落盘/清理端同源。
    let scope = persist_scope(app);
    let local = state.local_arc();
    let guard = local.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(store) = guard.as_ref() else {
        return;
    };
    // 先一次性清掉第五轮"只有服务器基址、无换行+账号段"的旧 scope：无法归属账号，
    // 等价一次 stream_reset，不许假装续上。幂等，删完后后续开库匹配 0 行。
    match store.core_legacy_scope_cleanup() {
        Ok((watermarks, events)) if watermarks + events > 0 => eprintln!(
            "[core-persist] 清理旧版无账号 scope：watermarks={watermarks} events={events}（一次性 stream_reset，不续旧游标）"
        ),
        Ok(_) => {}
        Err(e) => eprintln!("[core-persist] 旧版 scope 清理失败：{e:#}"),
    }
    if let Ok(max_seq) = store.core_watermark_max_seq() {
        core.advance_event_seq_to(max_seq);
    }
    let now = wxlike_core::types::now_ms() as i64;
    if let Err(e) = store.core_purge_retention(
        &scope,
        EVENT_STREAM_ID,
        CORE_JOURNAL_KEEP_EVENTS,
        CORE_JOURNAL_MAX_AGE_MS,
        now,
    ) {
        eprintln!("[core-persist] 启动保留清理失败：{e:#}");
    }
}
