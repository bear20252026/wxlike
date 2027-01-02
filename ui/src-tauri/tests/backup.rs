//! M-20：备份必须是加密 envelope；导入要验账号/结构/大小并原子替换。

use base64::Engine as _;
use serde_json::{json, Value};
use tauri::Manager as _;
use wxlike_ui_lib::core_bridge::{dispatch, CoreRequest, CoreState};
use wxlike_ui_lib::AppState;

mod support;

use crate::support::stack;

/// 进程级全局 `WXLIKE_DATA_DIR` 互斥锁（同一测试二进制内多个测试并行跑时必须串行化）。
///
/// `std::env::set_var` 改的是整个测试进程的环境变量；`cargo test` 默认在同一测试
/// 二进制内并行执行多个 `#[tokio::test]`，若两个测试各自把 `WXLIKE_DATA_DIR` 指到
/// 不同临时目录，`backup.create` 会读到被对方覆盖的值，把 `backup-device.key` 写进
/// 别人的目录，本测试再按自己的 `dir` 读取就会 NotFound（CI run 49259351048 竞态）。
/// 凡改动 `WXLIKE_DATA_DIR` 的测试都必须在开头持有本锁直到测试结束；跨 `.await`
/// 持有是刻意的，与 `shared_handlers.rs`/`core_bridge_e2e.rs`/`win_shell_e2e.rs`
/// 里的文件级 `SERIAL` 同一模式（`call()` 内部 spawn+join 不获取本锁，不会死锁）。
static DATA_DIR_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
    // 持有到测试结束：本测试会 set 进程级 WXLIKE_DATA_DIR，必须与同文件另一测试互斥。
    let _data_dir_guard = DATA_DIR_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if support::pg_url().is_none() {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 desktop 全栈备份测试（PG 作业执行）");
        return;
    }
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
    let db = dir.join("client.db");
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
    let key_path = dir.join("backup-device.key");
    assert!(
        key_path.is_file(),
        "backup.create 后本机备份密钥应落在测试数据目录 {}；当前 WXLIKE_DATA_DIR={:?}",
        dir.display(),
        std::env::var("WXLIKE_DATA_DIR")
    );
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
    // 信封 schema_version 记录导出时源库的 PRAGMA user_version（当前 = 统一 schema 版本 3）。
    assert_eq!(envelope["schema_version"], json!(3));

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

// ---------------------------------------------------------------------------
// 备份版本兼容：当前版本 round-trip、旧版头(1)接受且导入后真迁移、未来版本(4)明确拒绝。
//
// 注意：信封 schema_version 参与 ChaCha20-Poly1305 的 AAD 绑定（见 storage.inc::backup_aad），
// 因此不能在加密后裸改 JSON 头（会解密失败）；下面用本机备份密钥合法重加密来模拟
// 旧客户端(v1)/未来客户端(v4)产出的备份。
// ---------------------------------------------------------------------------

use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use rand::RngCore as _;
use sha2::{Digest as _, Sha256};

const TEST_BACKUP_FORMAT: &str = "wxlike-backup-v2";
const TEST_BACKUP_VERSION: i64 = 2;
const TEST_BACKUP_KEY_FILE: &str = "backup-device.key";

fn read_backup_key(dir: &std::path::Path) -> [u8; 32] {
    let bytes =
        std::fs::read(dir.join(TEST_BACKUP_KEY_FILE)).expect("backup.create 应已生成本机备份密钥");
    assert_eq!(bytes.len(), 32, "备份密钥长度应为 32 字节");
    let mut key = [0u8; 32];
    key.copy_from_slice(&bytes);
    key
}

/// 用本机备份密钥解密信封密文；AAD 与生产 `backup_aad` 逐字一致。
fn decrypt_envelope(env: &Value, key: &[u8; 32]) -> Vec<u8> {
    let account_id = env["account_id"].as_str().unwrap();
    let schema_version = env["schema_version"].as_i64().unwrap();
    let plaintext_size = env["plaintext_size"].as_u64().unwrap() as usize;
    let digest = env["digest"].as_str().unwrap();
    let aad = format!(
        "{TEST_BACKUP_FORMAT}\n{TEST_BACKUP_VERSION}\n{account_id}\n{schema_version}\n{plaintext_size}\n{digest}"
    );
    let cipher = ChaCha20Poly1305::new_from_slice(key).unwrap();
    let nonce = decode_b64(env["nonce"].as_str().unwrap());
    let ct = decode_b64(env["ciphertext"].as_str().unwrap());
    cipher
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &ct,
                aad: aad.as_bytes(),
            },
        )
        .expect("用本机密钥应能解密当前备份")
}

/// 用指定 schema_version 重新加密明文并重建信封（模拟旧 v1 / 未来 v3 客户端备份）。
fn rewrap_envelope(env: &Value, plaintext: &[u8], schema_version: i64, key: &[u8; 32]) -> String {
    let account_id = env["account_id"].as_str().unwrap().to_string();
    let plaintext_size = plaintext.len();
    let digest = hex::encode(Sha256::digest(plaintext));
    let aad = format!(
        "{TEST_BACKUP_FORMAT}\n{TEST_BACKUP_VERSION}\n{account_id}\n{schema_version}\n{plaintext_size}\n{digest}"
    );
    let cipher = ChaCha20Poly1305::new_from_slice(key).unwrap();
    let mut nonce_bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let ct = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: plaintext,
                aad: aad.as_bytes(),
            },
        )
        .expect("重加密备份");
    let mut out = env.clone();
    out["schema_version"] = json!(schema_version);
    out["plaintext_size"] = json!(plaintext_size);
    out["digest"] = json!(digest);
    out["nonce"] = json!(b64(&nonce_bytes));
    out["ciphertext"] = json!(b64(&ct));
    b64(serde_json::to_vec(&out).unwrap().as_slice())
}

/// 构造一份 user_version=1 的旧版备份库：含账号记录、local_messages 与同 msg_id 重复行。
fn build_legacy_v1_db(account_id: &str) -> Vec<u8> {
    let dir = std::env::temp_dir().join(format!(
        "wxlike-backup-v1db-{}-{}",
        std::process::id(),
        wxlike_core::types::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("legacy.db");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE core_kv (key TEXT PRIMARY KEY, value TEXT);
        CREATE TABLE local_messages (
            conv_id TEXT NOT NULL, seq INTEGER NOT NULL, msg_id TEXT NOT NULL,
            sender TEXT NOT NULL DEFAULT '', kind TEXT NOT NULL DEFAULT 'text',
            text TEXT, media_id TEXT, payload TEXT, quote_of TEXT,
            sent_at_ms INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (conv_id, seq, msg_id)
        );
        -- 注：列集合与生产 v1 建表一致（media_id/payload/quote_of 可空），
        -- 仅 user_version=1 且缺少 v2 部分唯一索引，模拟迁移前旧备份。
        INSERT INTO local_messages(conv_id,seq,msg_id,sender,kind,text,sent_at_ms) VALUES
          ('c1',1,'dup','me','text','old-a',1000),
          ('c1',5,'dup','me','text','winner-b',2000),
          ('c1',3,'dup','me','text','tie-c',2000),
          ('c1',1,'only','me','text','only',500);
        PRAGMA user_version = 1;
        "#,
    )
    .unwrap();
    conn.execute(
        "INSERT INTO core_kv(key,value) VALUES('account',?1)",
        rusqlite::params![serde_json::json!({"user_id": account_id}).to_string()],
    )
    .unwrap();
    drop(conn);
    let bytes = std::fs::read(&db).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    bytes
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn backup_accepts_legacy_schema_and_rejects_future_version() {
    // 持有到测试结束：本测试会 set 进程级 WXLIKE_DATA_DIR，必须与同文件另一测试互斥。
    let _data_dir_guard = DATA_DIR_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if support::pg_url().is_none() {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 desktop 全栈版本兼容测试（PG 作业执行）");
        return;
    }
    let (http, _quic, _platform) = stack().await;
    let name = format!(
        "backup_ver_{}_{}",
        std::process::id(),
        wxlike_core::types::now_ms()
    );
    let dir = std::env::temp_dir().join(format!(
        "wxlike-backup-ver-{}-{}",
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

    // 先建一份当前版本备份（同时生成本机备份密钥文件）。
    let created = call(&handle, "backup.create", json!({}));
    let outer = ok_data(&created, "创建当前备份")["base64"]
        .as_str()
        .unwrap()
        .to_string();
    let key_path = dir.join("backup-device.key");
    assert!(
        key_path.is_file(),
        "backup.create 后本机备份密钥应落在测试数据目录 {}；当前 WXLIKE_DATA_DIR={:?}",
        dir.display(),
        std::env::var("WXLIKE_DATA_DIR")
    );
    let key = read_backup_key(&dir);
    let outer_env: Value =
        serde_json::from_str(&String::from_utf8(decode_b64(&outer)).unwrap()).unwrap();

    // ① 当前版本备份 round-trip：verify valid，且回显 schema_version=3。
    let current_verify = call(&handle, "backup.verify", json!({"base64": outer}));
    let current_data = ok_data(&current_verify, "当前备份校验");
    assert_eq!(
        current_data["valid"],
        json!(true),
        "当前版本备份必须 valid: {current_data}"
    );
    assert_eq!(current_data["schema_version"], json!(3));

    // ③ 未来版本 4：合法重加密后仍被明确拒绝（reason 可识别），import 走 VALIDATION。
    let plaintext_current = decrypt_envelope(&outer_env, &key);
    let future_b64 = rewrap_envelope(&outer_env, &plaintext_current, 4, &key);
    let future_verify = call(&handle, "backup.verify", json!({"base64": future_b64}));
    let future_data = ok_data(&future_verify, "未来版本校验");
    assert_eq!(future_data["valid"], json!(false), "版本 4 必须判无效");
    let reason = future_data["reason"].as_str().unwrap_or_default();
    assert!(
        reason.contains("高于当前支持的 3"),
        "未来版本拒绝原因必须明确可识别: {reason}"
    );
    let future_import = call(
        &handle,
        "backup.import",
        json!({"base64": future_b64, "confirmation": "IMPORT"}),
    );
    assert_eq!(
        error_code(&future_import),
        "VALIDATION",
        "未来版本导入必须被拒绝"
    );

    // ②a 信封头改成旧版 1（同一密钥合法重加密）：verify 仍 valid（落在 [1,3] 区间）。
    let legacy_header_b64 = rewrap_envelope(&outer_env, &plaintext_current, 1, &key);
    let legacy_verify = call(
        &handle,
        "backup.verify",
        json!({"base64": legacy_header_b64}),
    );
    let legacy_data = ok_data(&legacy_verify, "旧版头校验");
    assert_eq!(
        legacy_data["valid"],
        json!(true),
        "信封头 1 属于可接受区间: {legacy_data}"
    );

    // ②b 真正的 v1 旧库备份（user_version=1 + 同 msg_id 重复行）导入后必须跑迁移：
    // user_version=3（统一 schema）、部分唯一索引建成、历史重复行被确定性归并为胜者。
    let v1_db = build_legacy_v1_db(&account_id);
    let v1_b64 = rewrap_envelope(&outer_env, &v1_db, 1, &key);
    let v1_import = call(
        &handle,
        "backup.import",
        json!({"base64": v1_b64, "confirmation": "IMPORT"}),
    );
    ok_data(&v1_import, "导入 v1 旧备份");

    let db_path = dir.join("client.db");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let user_version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        user_version, 3,
        "v1 备份导入后必须迁移到统一 user_version=3"
    );
    let index_sql: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='index' AND name='idx_local_messages_conv_msg_uniq'",
            [],
            |r| r.get(0),
        )
        .expect("迁移后必须建成部分唯一索引");
    assert!(
        index_sql.to_uppercase().contains("UNIQUE") && index_sql.contains("WHERE msg_id <> ''"),
        "索引必须是部分唯一索引: {index_sql}"
    );
    let dup_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM local_messages WHERE conv_id='c1' AND msg_id='dup'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(dup_count, 1, "历史重复行必须被归并为一条");
    let winner: String = conn
        .query_row(
            "SELECT text FROM local_messages WHERE conv_id='c1' AND msg_id='dup'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        winner, "winner-b",
        "保留规则：sent_at_ms 最大→seq 最大，胜者为 winner-b"
    );
}
