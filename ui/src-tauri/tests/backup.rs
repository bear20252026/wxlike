//! M-20：备份必须是加密 envelope；导入要验账号/结构/大小并原子替换。

use base64::Engine as _;
use serde_json::{json, Value};
use tauri::Manager as _;
use wxlike_ui_lib::core_bridge::{dispatch, CoreRequest, CoreState};
use wxlike_ui_lib::AppState;

mod support;

use crate::support::stack;

fn call(app: &tauri::AppHandle<tauri::test::MockRuntime>, action: &str, params: Value) -> Value {
    let handle = app.clone();
    let req = CoreRequest {
        action_id: action.to_string(),
        request_id: format!("backup-{action}"),
        idempotency_key: None,
        params,
    };
    std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        let core = handle.state::<CoreState>();
        serde_json::to_value(dispatch(&handle, &state, &core, req)).unwrap()
    })
    .join()
    .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

fn ok_data<'a>(reply: &'a Value, what: &str) -> &'a Value {
    assert_eq!(reply["ok"], json!(true), "{what} 必须成功：{reply}");
    &reply["data"]
}

fn error_code(reply: &Value) -> &str {
    assert_eq!(reply["ok"], json!(false), "必须失败：{reply}");
    reply["error"]["code"].as_str().unwrap_or_default()
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn decode_b64(raw: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(raw)
        .expect("base64")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn backup_is_encrypted_and_import_is_account_schema_size_checked() {
    let (http, _quic, _platform) = stack().await;
    let name = format!(
        "backup_{}_{}",
        std::process::id(),
        wxlike_core::types::now_ms()
    );
    let dir = std::env::temp_dir().join(format!(
        "wxlike-backup-{}-{}",
        std::process::id(),
        wxlike_core::types::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("WXLIKE_DATA_DIR", &dir);

    let app = tauri::test::mock_app();
    app.manage(CoreState::new());
    app.manage(AppState::new(&http));
    let handle = app.handle().clone();
    let registered = call(
        &handle,
        "identity.session.register",
        json!({"username": name, "password": "pw123456"}),
    );
    let account_id = ok_data(&registered, "注册")["account"]["user_id"]
        .as_str()
        .unwrap()
        .to_string();

    // 往本地库塞一条可识别的消息；备份必须把它加密，而不是 base64 明文带出去。
    let db = dir.join("messages.db");
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO local_messages
             (conv_id, seq, msg_id, sender, kind, text, sent_at_ms)
             VALUES ('conv-backup', 1, 'msg-backup', 'me', 'text', 'backup-secret-content', 1)",
            [],
        )
        .unwrap();
    }

    let created = call(&handle, "backup.create", json!({}));
    let data = ok_data(&created, "创建备份");
    let outer = data["base64"].as_str().unwrap();
    let envelope_bytes = decode_b64(outer);
    let envelope_text = String::from_utf8(envelope_bytes.clone()).unwrap();
    assert!(
        !envelope_text.contains("SQLite format 3"),
        "外层不能再是明文 SQLite"
    );
    assert!(
        !envelope_text.contains("backup-secret-content"),
        "消息正文不能出现在备份信封里"
    );
    let envelope: Value = serde_json::from_str(&envelope_text).unwrap();
    assert_eq!(envelope["format"], json!("wxlike-backup-v2"));
    assert_eq!(envelope["account_id"], json!(account_id));
    assert_eq!(envelope["schema_version"], json!(1));

    let verified = call(&handle, "backup.verify", json!({"base64": outer}));
    let verified_data = ok_data(&verified, "校验备份");
    assert_eq!(verified_data["valid"], json!(true), "{verified_data}");

    // 篡改密文：verify 必须拒绝，import 也不能替换本地库。
    let mut tampered = envelope.clone();
    let cipher = tampered["ciphertext"].as_str().unwrap();
    let mut raw = decode_b64(cipher);
    raw[0] ^= 0x01;
    tampered["ciphertext"] = json!(b64(&raw));
    let tampered_b64 = b64(serde_json::to_vec(&tampered).unwrap().as_slice());
    let tampered_verify = call(&handle, "backup.verify", json!({"base64": tampered_b64}));
    assert_eq!(
        ok_data(&tampered_verify, "校验篡改备份")["valid"],
        json!(false),
        "篡改后的备份必须判无效"
    );
    let tampered_import = call(
        &handle,
        "backup.import",
        json!({"base64": tampered_b64, "confirmation": "IMPORT"}),
    );
    assert_eq!(error_code(&tampered_import), "VALIDATION");

    // 正确导入：消息行仍在；导入后的库没有 bearer。
    let imported = call(
        &handle,
        "backup.import",
        json!({"base64": outer, "confirmation": "IMPORT"}),
    );
    ok_data(&imported, "导入备份");
    let conn = rusqlite::Connection::open(&db).unwrap();
    let text: String = conn
        .query_row(
            "SELECT text FROM local_messages WHERE msg_id = 'msg-backup'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(text, "backup-secret-content");
    let token: Option<String> = conn
        .query_row(
            "SELECT value FROM core_kv WHERE key = 'auth_token'",
            [],
            |r| r.get(0),
        )
        .ok();
    assert!(token.is_none(), "备份/导入不能把旧 bearer 带回本地库");

    // 换账号后，同一份备份必须按“其他账号”拒绝，不能覆盖新账号的库。
    let other = call(
        &handle,
        "identity.session.register",
        json!({"username": format!("{name}_b"), "password": "pw123456"}),
    );
    ok_data(&other, "注册第二个账号");
    let mismatch = call(&handle, "backup.verify", json!({"base64": outer}));
    assert_eq!(
        ok_data(&mismatch, "跨账号校验")["valid"],
        json!(false),
        "跨账号备份不能通过校验"
    );
    let mismatch_import = call(
        &handle,
        "backup.import",
        json!({"base64": outer, "confirmation": "IMPORT"}),
    );
    assert_eq!(error_code(&mismatch_import), "VALIDATION");

    // 旧版裸 SQLite base64 必须走拒绝路径，不再因为 magic 就替换 live DB。
    let legacy = b64(b"SQLite format 3\0legacy");
    let legacy_verify = call(&handle, "backup.verify", json!({"base64": legacy}));
    assert_eq!(ok_data(&legacy_verify, "校验旧格式")["valid"], json!(false));
    let legacy_import = call(
        &handle,
        "backup.import",
        json!({"base64": legacy, "confirmation": "IMPORT"}),
    );
    assert_eq!(error_code(&legacy_import), "VALIDATION");
}
