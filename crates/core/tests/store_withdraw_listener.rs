//! 撤回 hook：`Store::withdraw` 仅在确实把一条消息从可见置为 withdrawn 时
//! 通知 `AppendListener::on_withdraw` 一次（搜索索引据此删除文档/词项）。

use std::sync::{Arc, Mutex};

use wxlike_core::store::{AppendListener, Store};
use wxlike_core::Envelope;

#[derive(Default)]
struct Recorder {
    appends: Mutex<Vec<(String, i64)>>,
    withdraws: Mutex<Vec<(String, i64)>>,
}

impl AppendListener for Recorder {
    fn on_append(&self, conv_id: &str, seq: i64, _env: &Envelope) {
        self.appends
            .lock()
            .unwrap()
            .push((conv_id.to_string(), seq));
    }

    fn on_withdraw(&self, conv_id: &str, seq: i64) {
        self.withdraws
            .lock()
            .unwrap()
            .push((conv_id.to_string(), seq));
    }
}

#[test]
fn withdraw_notifies_listener_once_for_the_withdrawn_row() {
    let store = Store::open(None).expect("open in-memory store");
    let recorder = Arc::new(Recorder::default());
    store.set_append_listener(recorder.clone());

    let env = Envelope::direct("d-alice~bob", "alice", vec!["bob".into()], 1, "secret");
    let seq = store
        .append(&env, false)
        .expect("append")
        .expect("first append inserts");
    assert_eq!(
        recorder.appends.lock().unwrap().as_slice(),
        [("d-alice~bob".to_string(), seq)]
    );

    // 非作者/未知会话撤回失败：不得触发 on_withdraw。
    assert!(!store
        .withdraw(&env.msg_id, "d-alice~bob", "mallory")
        .expect("wrong sender withdraw"));
    assert!(!store
        .withdraw(&env.msg_id, "d-other", "alice")
        .expect("wrong conv withdraw"));
    assert!(recorder.withdraws.lock().unwrap().is_empty());

    // 作者首次撤回落库：恰触发一次 on_withdraw(conv_id, seq)。
    assert!(store
        .withdraw(&env.msg_id, "d-alice~bob", "alice")
        .expect("author withdraw"));
    assert_eq!(
        recorder.withdraws.lock().unwrap().as_slice(),
        [("d-alice~bob".to_string(), seq)]
    );

    // 重复撤回 no-op：不得再次通知。
    assert!(!store
        .withdraw(&env.msg_id, "d-alice~bob", "alice")
        .expect("repeat withdraw"));
    assert_eq!(recorder.withdraws.lock().unwrap().len(), 1);

    // 未知 msg_id 也不得伪装成成功并通知。
    let unknown = [7u8; 16];
    assert!(!store
        .withdraw(&unknown, "d-alice~bob", "alice")
        .expect("unknown id withdraw"));
    assert_eq!(recorder.withdraws.lock().unwrap().len(), 1);
}

struct NoopListener;

impl AppendListener for NoopListener {
    fn on_append(&self, _conv_id: &str, _seq: i64, _env: &Envelope) {}
}

#[test]
fn default_on_withdraw_keeps_existing_listeners_compilable_and_harmless() {
    let store = Store::open(None).expect("open in-memory store");
    store.set_append_listener(Arc::new(NoopListener));
    let env = Envelope::direct("c1", "alice", vec!["bob".into()], 1, "hello");
    let _seq = store.append(&env, false).expect("append").expect("inserts");
    assert!(store
        .withdraw(&env.msg_id, "c1", "alice")
        .expect("withdraw"));
}
