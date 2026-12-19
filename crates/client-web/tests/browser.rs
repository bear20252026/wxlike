//! 浏览器端验收（wasm-bindgen-test）：这些用例**必须在真实浏览器里跑**。
//!
//!   wasm-pack test --headless --chrome crates/client-web
//!
//! 为什么不能只在原生上测：`wasm` 编译绿不等于能跑。IndexedDB 的事务时序、
//! WebCrypto 的随机数、`fetch` 的 AbortSignal、页面冻结恢复，这些行为只在
//! 浏览器里成立——把它们写成"能编译就过"的测试，等于没测。
//!
//! 覆盖的验收项：
//!
//! 1. 缓存加解密（含"密钥换了必须解不开"）；
//! 2. IndexedDB 建库 / 升级 / 读写 / 幂等事件 / 游标不回退；
//! 3. 断网恢复：fetch 失败被映射成 `Offline`（可重试），不是 `Protocol`；
//! 4. 刷新重放：游标之后的本地事件能读回来；
//! 5. 跨 tab 单实例：第二次抢锁失败。

#![cfg(target_arch = "wasm32")]

use wasm_bindgen_test::*;
#[cfg(feature = "ws-fixture")]
use wxlike_client_core::ports::EventSource;
use wxlike_client_core::ports::{LocalStore, Secret, Secrets, StoreError, Transport};
use wxlike_client_web::crypto::{WebCacheCipher, WebSecrets};
use wxlike_client_web::fetch::FetchTransport;
use wxlike_client_web::idb::IdbStore;
use wxlike_client_web::policy::{classify, is_sensitive_cache, PageState, StorageMode};
use wxlike_client_web::ws::WebSocketEvents;
use wxlike_types::{ConvId, Cursor, CursorKind, EventEnvelope, EventId, EventKind, Seq};

wasm_bindgen_test_configure!(run_in_browser);

fn event(id: &str, seq: u64) -> EventEnvelope {
    EventEnvelope::new(
        EventId::parse(id).expect("event id"),
        Seq::new(seq),
        EventKind::MessageNew,
        serde_json::json!({"text": "你好"}),
        1_700_000_000_000,
    )
}

fn event_in(id: &str, conv: &ConvId, seq: u64) -> EventEnvelope {
    event(id, seq).with_conv(conv.clone())
}

#[wasm_bindgen_test]
async fn cache_cipher_round_trips_and_rejects_a_foreign_key() {
    let cipher = WebCacheCipher::new(&[7u8; 32]).expect("cipher");
    let sealed = cipher.seal(b"hello").expect("加密");
    assert_ne!(sealed, b"hello".to_vec());
    assert_eq!(cipher.open(&sealed).expect("解密"), b"hello");
    let other = WebCacheCipher::new(&[8u8; 32]).expect("另一个 cipher");
    assert!(other.open(&sealed).is_err(), "换密钥必须解不开");
}

#[wasm_bindgen_test]
async fn secrets_round_trip_through_local_storage() {
    let secrets = WebSecrets::new().expect("localStorage");
    secrets
        .put("test-token", Secret::from_text("abc"))
        .await
        .expect("写");
    let got = secrets.get("test-token").await.expect("读").expect("存在");
    assert_eq!(got.expose(), b"abc");
    secrets.delete("test-token").await.expect("删");
    assert!(secrets.get("test-token").await.expect("读").is_none());
}

#[wasm_bindgen_test]
async fn idb_is_idempotent_on_event_id_and_cursor_never_rewinds() {
    let store = IdbStore::open().await.expect("打开 IndexedDB");
    store.purge().await.expect("清空");
    assert!(store.append_event(&event("evt-1", 1)).await.expect("首次"));
    assert!(!store.append_event(&event("evt-1", 1)).await.expect("重复"));
    assert!(store
        .append_event(&event("evt-2", 2))
        .await
        .expect("第二条"));
    let rows = store.events_after(None, None, 10).await.expect("读");
    assert_eq!(rows.len(), 2);

    store
        .put_cursor(&Cursor::at(CursorKind::Event, Seq::new(2)))
        .await
        .expect("游标前进");
    let err = store
        .put_cursor(&Cursor::at(CursorKind::Event, Seq::new(1)))
        .await
        .expect_err("回退");
    assert!(matches!(err, StoreError::Corrupt(_)), "{err:?}");
    store.purge().await.expect("收尾");
}

#[wasm_bindgen_test]
async fn idb_cursors_and_replay_are_per_conversation() {
    let store = IdbStore::open().await.expect("打开 IndexedDB");
    store.purge().await.expect("清空");
    let a = ConvId::parse("d-alice~bob").expect("A");
    let b = ConvId::parse("d-alice~carol").expect("B");
    store
        .append_event(&event_in("a-1", &a, 1))
        .await
        .expect("A1");
    store
        .append_event(&event_in("a-2", &a, 2))
        .await
        .expect("A2");
    store
        .append_event(&event_in("b-10", &b, 10))
        .await
        .expect("B10");
    store
        .put_cursor(&Cursor::at_conv(CursorKind::Event, &a, Seq::new(2)))
        .await
        .expect("A 游标");
    store
        .put_cursor(&Cursor::at_conv(CursorKind::Event, &b, Seq::new(10)))
        .await
        .expect("B 游标");
    let a_rows = store
        .events_after(Some(&a), None, 10)
        .await
        .expect("A 全量");
    assert_eq!(a_rows.len(), 2, "只能读到 A 的事件");
    assert!(store
        .events_after(
            Some(&a),
            Some(&Cursor::at_conv(CursorKind::Event, &a, Seq::new(2))),
            10,
        )
        .await
        .expect("A 之后")
        .is_empty());
    assert!(store.cursor(None).await.expect("全局槽").is_none());
    store.purge().await.expect("收尾");
}

#[wasm_bindgen_test]
async fn idb_commit_event_with_cursor_repairs_duplicate_and_never_rewinds() {
    let store = IdbStore::open().await.expect("打开 IndexedDB");
    store.purge().await.expect("清空");
    assert!(store
        .append_event_with_cursor(&event("evt-1", 3))
        .await
        .expect("首次提交"));
    let cursor = store.cursor(None).await.expect("游标").expect("已写");
    assert_eq!(cursor.decode().expect("解码").seq, Seq::new(3));
    // 重复事件：fresh=false，游标不回退。
    assert!(!store
        .append_event_with_cursor(&event("evt-1", 3))
        .await
        .expect("重复提交"));
    // 乱序迟到 seq=5 再 seq=4：事件照存，游标保持最高水位 5。
    assert!(store
        .append_event_with_cursor(&event("evt-5", 5))
        .await
        .expect("seq5"));
    assert!(store
        .append_event_with_cursor(&event("evt-4", 4))
        .await
        .expect("乱序"));
    let cursor = store.cursor(None).await.expect("游标").expect("已写");
    assert_eq!(cursor.decode().expect("解码").seq, Seq::new(5));
    let rows = store.events_after(None, None, 10).await.expect("读");
    assert_eq!(rows.len(), 3, "evt-1/5/4 三条，重复 evt-1 不新增");
    store.purge().await.expect("收尾");
}

#[wasm_bindgen_test]
async fn idb_commit_event_with_cursor_keeps_conversation_scope() {
    let store = IdbStore::open().await.expect("打开 IndexedDB");
    store.purge().await.expect("清空");
    let a = ConvId::parse("d-alice~bob").expect("A");
    store
        .append_event_with_cursor(&event_in("a-1", &a, 2))
        .await
        .expect("A1");
    let cursor_a = store.cursor(Some(&a)).await.expect("A 游标").expect("已写");
    assert_eq!(cursor_a.decode().expect("解码").seq, Seq::new(2));
    assert!(store.cursor(None).await.expect("全局槽").is_none());
    store.purge().await.expect("收尾");
}

#[wasm_bindgen_test]
async fn idb_survives_a_reopen_which_is_what_refresh_replay_needs() {
    {
        let store = IdbStore::open().await.expect("打开");
        store.purge().await.expect("清空");
        store.append_event(&event("evt-9", 9)).await.expect("写");
    }
    // 模拟刷新：重新 open，数据还在
    let reopened = IdbStore::open().await.expect("重开");
    let rows = reopened.events_after(None, None, 10).await.expect("读");
    assert_eq!(rows.len(), 1, "刷新之后事件必须还在");
    assert_eq!(rows[0].event_id.as_str(), "evt-9");
    reopened.purge().await.expect("收尾");
}

/// 让我们自己的 future 活到下一个宏任务（IndexedDB 事件在任务队列里派发）。
async fn wait_ms(ms: i32) {
    use wasm_bindgen::JsCast as _;
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        web_sys::window()
            .expect("window")
            .set_timeout_with_callback_and_timeout_and_arguments_0(resolve.unchecked_ref(), ms)
            .expect("setTimeout");
    });
    wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .expect("定时器");
}

/// M-16：两个连接同时 append 同一条事件，只能有一个 `true`、库里只能有一行。
///
/// 旧实现先 `get` 再 `put`，两个事务都能读到"不存在"，于是都返回 true，
/// 后写者覆盖前者——调用方会以为两条都写成功（游标据此前进就可能跳过事件）。
#[wasm_bindgen_test]
async fn concurrent_appends_of_one_event_have_exactly_one_winner() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use wasm_bindgen_futures::spawn_local;

    let first = IdbStore::open().await.expect("连接 1");
    first.purge().await.expect("清空");
    let second = IdbStore::open().await.expect("连接 2");

    let results = Rc::new(RefCell::new(Vec::<bool>::new()));
    for store in [first, second] {
        let results = Rc::clone(&results);
        let ev = event("evt-race", 7);
        spawn_local(async move {
            let inserted = store.append_event(&ev).await.expect("append");
            results.borrow_mut().push(inserted);
        });
    }
    for _ in 0..40 {
        if results.borrow().len() >= 2 {
            break;
        }
        wait_ms(25).await;
    }
    let mut got = results.borrow().clone();
    got.sort_unstable();
    assert_eq!(
        got,
        vec![false, true],
        "同一条事件只能有一个写入者，实际 {got:?}"
    );

    let verify = IdbStore::open().await.expect("校验连接");
    let rows = verify.events_after(None, None, 10).await.expect("读");
    assert_eq!(rows.len(), 1, "并发写入不能产生两行");
    verify.purge().await.expect("收尾");
}

#[wasm_bindgen_test]
async fn offline_fetch_is_retryable_not_a_protocol_error() {
    // 指向一个必然连不上的地址：浏览器报 TypeError → Offline
    let transport = FetchTransport::new("http://127.0.0.1:1");
    let request = wxlike_client_core::ports::TransportRequest::get("/api/me");
    let error = transport.send(request).await.expect_err("必须失败");
    let domain = error.into_domain();
    assert_eq!(domain.code(), "unavailable");
    assert!(domain.is_retryable(), "断网必须可重试");
}

#[wasm_bindgen_test]
fn websocket_url_swaps_the_scheme() {
    assert_eq!(
        WebSocketEvents::url_for("https://im.example.com", "/api/ws"),
        "wss://im.example.com/api/ws"
    );
    assert_eq!(
        WebSocketEvents::url_for("http://127.0.0.1:8080/", "/api/ws"),
        "ws://127.0.0.1:8080/api/ws"
    );
}

#[wasm_bindgen_test]
async fn second_tab_cannot_take_the_lease_while_the_first_holds_it() {
    use wxlike_client_core::ports::Platform;
    let first = wxlike_client_web::platform::WebPlatform::new();
    let lock = first.acquire_instance_lock().await.expect("第一把");
    let second = wxlike_client_web::platform::WebPlatform::new();
    let err = second.acquire_instance_lock().await.expect_err("第二把");
    assert_eq!(
        err,
        wxlike_client_core::ports::PlatformError::AlreadyRunning
    );
    drop(lock);
    second.acquire_instance_lock().await.expect("释放后可再抢");
}

/// M-17：续约必须先确认租约仍属于自己。
///
/// 伪造成"另一个 tab 在有效期内持有"，`renew_lease()` 必须返回 false 且**不覆盖**
/// 对方的租约；等对方过期后，本 tab 才能重新续上。
#[wasm_bindgen_test]
async fn renewing_a_lease_owned_by_another_tab_is_refused() {
    use wxlike_client_core::ports::Platform;
    use wxlike_client_web::platform::{WebPlatform, LEASE_KEY, LEASE_MS};

    let first = WebPlatform::new();
    let lock = first.acquire_instance_lock().await.expect("先拿到租约");
    assert!(first.renew_lease(), "自己持有，续约应当成功");

    let storage = web_sys::window()
        .expect("window")
        .local_storage()
        .expect("localStorage 可用")
        .expect("localStorage 存在");
    let now = js_sys::Date::now() as i64;

    // 另一个 tab 在有效期内持有：不能续、也不能把人家的键覆盖掉。
    storage
        .set_item(
            LEASE_KEY,
            &format!("other-tab|{}", now.saturating_add(LEASE_MS as i64)),
        )
        .expect("写测试租约");
    assert!(!first.renew_lease(), "别人的有效租约不能续");
    assert_eq!(
        storage.get_item(LEASE_KEY).unwrap().unwrap(),
        format!("other-tab|{}", now.saturating_add(LEASE_MS as i64)),
        "续约失败时不能改写对方的租约"
    );

    // 对方已过期：本 tab 可以接手并续上。
    storage
        .set_item(LEASE_KEY, &format!("other-tab|{}", now.saturating_sub(1)))
        .expect("写过期的测试租约");
    assert!(first.renew_lease(), "过期后应当可以接手");
    assert!(
        storage
            .get_item(LEASE_KEY)
            .unwrap()
            .unwrap()
            .starts_with("tab-"),
        "续约后租约应属于本 tab"
    );
    drop(lock);
}

#[wasm_bindgen_test]
fn policy_covers_the_browser_specific_failures() {
    assert_eq!(
        classify("QuotaExceededError", "quota"),
        StoreError::QuotaExceeded
    );
    assert!(!StorageMode::Unavailable.can_queue());
    assert!(is_sensitive_cache("msg:d-a~b"));
    assert!(!PageState::Frozen.needs_resync(PageState::Frozen));
    assert!(PageState::Visible.needs_resync(PageState::Frozen));
}

/// C-04 的真实浏览器验收：连本地 `ws_fixture.py`，走 v3 握手、收消息、
/// 断线重连并按会话 seq 发 `Resume`。
///
/// 默认 `#[ignore]`：普通 `wasm-pack test` 不要求外部 fixture；CI 的
/// `scripts/test-ws-browser.sh` 会先起 fixture，再带 `-- --ignored` 跑这一条。
#[cfg(feature = "ws-fixture")]
#[wasm_bindgen_test]
async fn ws_v3_authenticates_subscribes_and_resumes_after_reconnect() {
    use wxlike_client_web::ws::WebSocketEvents;
    use wxlike_types::SubscribeRequest;

    let request = SubscribeRequest::all();
    let mut source = WebSocketEvents::open(
        "ws://127.0.0.1:18765/ws",
        "browser-test-token",
        "web-browser-test",
        &request,
    )
    .expect("connect");

    let first = source
        .next()
        .await
        .expect("first next")
        .expect("first event");
    assert_eq!(first.seq, Seq::new(42));
    assert_eq!(first.payload["body"]["text"], "first");
    assert_eq!(first.payload["conv_id"], "d-browser-test");

    // fixture 发完第一条就关连接；下一次 next 必须重连、带 cursor=42 发
    // Resume，服务端只在这条路径上回 seq=43。
    let second = source
        .next()
        .await
        .expect("second next")
        .expect("second event");
    assert_eq!(second.seq, Seq::new(43));
    assert_eq!(second.payload["body"]["text"], "second");
    source.close().await;
}
