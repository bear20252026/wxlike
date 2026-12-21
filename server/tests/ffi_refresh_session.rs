//! issue #571 方向 1 集成验收：FFI 401 续期走共享端侧内核 `refresh_kernel`，
//! 打真实 `/api/sessions/refresh` 验证令牌轮换、内存回灌与再次续期（单飞链路可用）。

use std::path::PathBuf;
use std::time::Duration;

use wxlike_ffi::WxlikeClient;
use wxlike_server::{start_stack, StackOptions};

fn temp_db(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "wxlike-ffi-refresh-{}-{}-{}.db",
        std::process::id(),
        tag,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

fn cleanup_db(path: &PathBuf) {
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ffi_refresh_session_rotates_tokens_and_reports_flags() {
    let stack = start_stack(StackOptions::test_in_memory()).await.unwrap();
    let base = format!("http://{}", stack.http_addr);
    let db = temp_db("rotation");
    let client = WxlikeClient::new(base, db.to_string_lossy().into_owned()).unwrap();
    client.register("refresh-user".into(), "pw".into()).unwrap();

    let old_access = client
        .session_token()
        .expect("register 应写入 access token");
    let old_refresh = client
        .session_refresh_token()
        .expect("register 应签发 refresh_token");

    // 第一次续期（单飞协调器 leader）：拿到轮换后的新令牌对并回灌内存槽。
    let first = client.refresh_session().unwrap();
    assert!(first.refreshed, "续期应成功：{:?}", first.error);
    assert!(!first.retryable);
    assert!(!first.logout_required);
    assert!(first.error.is_empty());
    let new_access = client.session_token().expect("续期后应有 access token");
    let new_refresh = client
        .session_refresh_token()
        .expect("续期后应有 refresh token");
    assert_ne!(new_access, old_access, "access token 应轮换");
    assert_ne!(new_refresh, old_refresh, "refresh token 应轮换");

    // 新 refresh 继续可用（链未被破坏）。
    let second = client.refresh_session().unwrap();
    assert!(second.refreshed, "二次续期应成功：{:?}", second.error);
    let third_access = client.session_token().expect("二次续期后应有 access token");
    assert_ne!(third_access, new_access);

    // 小睡避免测试结束与后台线程竞争（WxlikeClient drop 会停 pump）。
    tokio::time::sleep(Duration::from_millis(50)).await;
    drop(client);
    cleanup_db(&db);
}
