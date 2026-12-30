//! 会话凭证的 OS 密钥端口持久化（Rust `Secrets` seam）。
//!
//! 注入 [`crate::secrets::SecretStore`] 后，会话凭证以单条 JSON 存入
//! `session.credentials.v1`（字节由原生壳 OS 存储加密）；状态机在 `refresh.gate`
//! 临界区内自动：
//!  - 登录/续期成功后覆盖写入最新 access/refresh/expires/user_id/server；
//!  - `clear_token`/登出/续期被拒时删除；
//!  - 冷启动 [`WxlikeClient::restore_session`] 读取、校验并把三元组注入内存槽。
//!
//! 失败不阻断内存会话，但写入 [`WxlikeClient::session_persistence_error`] 供壳展示；
//! 绝不把 token 明文写 SQLite，也不在错误信息中回显密钥内容。

use serde_json::{json, Value};
use wxlike_client_core::ports::Secret;
use wxlike_client_core::refresh_kernel::SessionMutation;

use super::panic_guard::catch_result;
use super::*;

/// OS 密钥里保存会话凭证的固定 key。
pub(super) const SESSION_SECRET_KEY: &str = "session.credentials.v1";
const SESSION_SECRET_VERSION: u64 = 1;

#[uniffi::export]
impl WxlikeClient {
    /// 调用方必须已持有 `refresh.gate`：把当前内存会话完整快照写入 OS 密钥端口。
    ///
    /// 无注入端口或尚未登录时直接跳过；成功清空持久化错误，失败记录原因但不抛出，
    /// 不破坏已完成的登录/续期内存状态。
    pub(super) fn persist_session_secret_locked(&self) {
        let Some(secrets) = &self.session_secrets else {
            return;
        };
        let Some(access) = self.token() else {
            return;
        };
        let payload = json!({
            "version": SESSION_SECRET_VERSION,
            "server": self.base,
            "user_id": self.my_id(),
            "access_token": access,
            "refresh_token": self.refresh_token.lock().unwrap_or_else(PoisonError::into_inner).clone(),
            "expires_at_ms": *self.expires_at_ms.lock().unwrap_or_else(PoisonError::into_inner),
        });
        let bytes = match serde_json::to_vec(&payload) {
            Ok(bytes) => bytes,
            Err(err) => {
                self.record_session_persistence_error(format!("会话凭证序列化失败：{err}"));
                return;
            }
        };
        let result = crate::secrets::run_ready(secrets.put(SESSION_SECRET_KEY, Secret::new(bytes)));
        match result {
            Ok(()) => self.clear_session_persistence_error(),
            Err(err) => self.record_session_persistence_error(err.to_string()),
        }
    }

    /// 调用方必须已持有 `refresh.gate`：删除 OS 密钥里的会话凭证（幂等 best-effort）。
    pub(super) fn delete_session_secret_locked(&self) {
        let Some(secrets) = &self.session_secrets else {
            return;
        };
        match crate::secrets::run_ready(secrets.delete(SESSION_SECRET_KEY)) {
            Ok(()) => self.clear_session_persistence_error(),
            Err(err) => self.record_session_persistence_error(err.to_string()),
        }
    }

    /// 冷启动从 OS 密钥恢复完整会话（access/refresh/expires/user_id/server）。
    ///
    /// 返回：
    /// - `Ok(false)`：端口未注入或没有已保存会话（未登录，不算错误）；
    /// - `Ok(true)`：已校验并注入内存槽，`session().signed_in == true`；
    /// - `Err`：条目损坏、字段不完整或 `server` 与当前客户端不一致——损坏条目会被
    ///   删除并拒绝恢复，由壳展示原因并停在未登录态。
    pub fn restore_session(&self) -> Result<bool, WxlikeError> {
        catch_result(|| {
            let Some(secrets) = &self.session_secrets else {
                return Ok(false);
            };
            let Some(raw) = crate::secrets::run_ready(secrets.get(SESSION_SECRET_KEY))? else {
                return Ok(false);
            };
            let parsed: Value = match serde_json::from_slice(raw.expose()) {
                Ok(value) => value,
                Err(_) => {
                    // 篡改/损坏条目不可信：删除后拒绝恢复，避免每次启动重复撞坏数据。
                    self.delete_session_secret_locked();
                    return Err(WxlikeError::invalid(
                        "持久化会话反序列化失败，已删除损坏条目并拒绝恢复",
                    ));
                }
            };
            let version = parsed.get("version").and_then(Value::as_u64);
            let server = parsed.get("server").and_then(Value::as_str).unwrap_or("");
            let access = parsed
                .get("access_token")
                .and_then(Value::as_str)
                .unwrap_or("");
            let refresh = parsed
                .get("refresh_token")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty());
            let expires_at_ms = parsed
                .get("expires_at_ms")
                .and_then(Value::as_i64)
                .filter(|value| *value > 0);
            let user_id = parsed
                .get("user_id")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty());
            let valid = version == Some(SESSION_SECRET_VERSION)
                && server == self.base
                && usable_token(access)
                && refresh.is_none_or(usable_token);
            if !valid {
                self.delete_session_secret_locked();
                return Err(WxlikeError::invalid(
                    "持久化会话字段不完整或服务端不一致，已删除条目并拒绝恢复",
                ));
            }
            if let Some(uid) = user_id {
                // 先恢复本地身份 meta，再统一走会话变更状态机（epoch+1、中止在途刷新）。
                let _gate = self.refresh.gate_lock();
                self.set_my_id(uid)?;
                self.commit_session_change_locked(&SessionMutation::InjectRestored {
                    access: access.to_string(),
                    refresh: refresh.map(str::to_string),
                    expires_at_ms,
                })?;
                self.persist_session_secret_locked();
            } else {
                self.commit_session_change(SessionMutation::InjectRestored {
                    access: access.to_string(),
                    refresh: refresh.map(str::to_string),
                    expires_at_ms,
                })?;
            }
            Ok(true)
        })
    }

    /// 壳侧兼容迁移入口：把当前内存会话立即写入注入的 OS 密钥端口。
    ///
    /// 主路径（登录/恢复/刷新/登出）由状态机自动持久化；只有旧壳把历史
    /// Keychain/Keystore 条目经 `set_session_credentials` 注入内存后，需要显式
    /// 调一次把旧凭证迁入新的 Rust `Secrets` seam。写入失败返回错误并保留
    /// `session_persistence_error()` 供展示。
    pub fn persist_session_now(&self) -> Result<(), WxlikeError> {
        catch_result(|| {
            let _gate = self.refresh.gate_lock();
            if self.token().is_none() {
                return Err(WxlikeError::invalid("当前未登录，无法持久化会话"));
            }
            self.persist_session_secret_locked();
            let error = self
                .session_persistence_error
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            match error {
                Some(message) => Err(WxlikeError::invalid(format!(
                    "会话写入系统密钥失败：{message}"
                ))),
                None => Ok(()),
            }
        })
    }

    /// 最近一次 OS 密钥读写失败原因（成功后清空）；无失败返回 `None`。
    pub fn session_persistence_error(&self) -> Option<String> {
        catch_or(
            || {
                self.session_persistence_error
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
            },
            None,
        )
    }

    pub(super) fn record_session_persistence_error(&self, message: String) {
        *self
            .session_persistence_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(message);
    }

    fn clear_session_persistence_error(&self) {
        *self
            .session_persistence_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::SecretStore;
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    const LOGIN_BODY: &str = r#"{
        "user_id": "alice",
        "name": "alice",
        "token": "access-secret-xyz-123",
        "refresh_token": "refresh-secret-abc-456",
        "expires_at": 1893456000000
    }"#;
    const ROTATED_BODY: &str = r#"{
        "access_token": "rotated-access-2",
        "refresh_token": "rotated-refresh-2",
        "expires_at_ms": 1893456001000
    }"#;

    #[derive(Default)]
    struct MemSecretStore {
        map: Mutex<HashMap<String, Vec<u8>>>,
        fail_put: AtomicBool,
    }

    impl SecretStore for MemSecretStore {
        fn get(&self, key: String) -> Option<Vec<u8>> {
            self.map.lock().unwrap().get(&key).cloned()
        }

        fn put(&self, key: String, value: Vec<u8>) -> bool {
            if self.fail_put.load(Ordering::SeqCst) {
                return false;
            }
            self.map.lock().unwrap().insert(key, value);
            true
        }

        fn delete(&self, key: String) -> bool {
            self.map.lock().unwrap().remove(&key);
            true
        }
    }

    struct SharedStore(Arc<MemSecretStore>);

    impl SecretStore for SharedStore {
        fn get(&self, key: String) -> Option<Vec<u8>> {
            self.0.get(key)
        }

        fn put(&self, key: String, value: Vec<u8>) -> bool {
            self.0.put(key, value)
        }

        fn delete(&self, key: String) -> bool {
            self.0.delete(key)
        }
    }

    struct TestServer {
        addr: std::net::SocketAddr,
        stop: Arc<AtomicBool>,
    }

    impl TestServer {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            let addr = listener.local_addr().expect("addr");
            listener.set_nonblocking(true).expect("nonblocking");
            let stop = Arc::new(AtomicBool::new(false));
            let stop_thread = stop.clone();
            std::thread::spawn(move || {
                while !stop_thread.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ =
                                stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                            // 读到完整请求（含 Content-Length 请求体）再回包；Windows 上
                            // 留下未读字节就关闭会让内核发 RST，客户端刷新会被误判成连接中断。
                            let mut raw = Vec::new();
                            let mut buf = [0u8; 4096];
                            loop {
                                let n = match stream.read(&mut buf) {
                                    Ok(0) | Err(_) => break,
                                    Ok(n) => n,
                                };
                                raw.extend_from_slice(&buf[..n]);
                                if let Some(head_end) =
                                    raw.windows(4).position(|window| window == b"\r\n\r\n")
                                {
                                    let headers = String::from_utf8_lossy(&raw[..head_end]);
                                    let content_len = headers
                                        .lines()
                                        .find_map(|line| {
                                            let (name, value) = line.split_once(':')?;
                                            if name.eq_ignore_ascii_case("content-length") {
                                                value.trim().parse::<usize>().ok()
                                            } else {
                                                None
                                            }
                                        })
                                        .unwrap_or(0);
                                    if raw.len() >= head_end + 4 + content_len {
                                        break;
                                    }
                                }
                                if raw.len() > 64 * 1024 {
                                    break;
                                }
                            }
                            let req = String::from_utf8_lossy(&raw);
                            let body = if req.starts_with("POST /api/sessions/refresh") {
                                ROTATED_BODY
                            } else {
                                LOGIN_BODY
                            };
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                body.len(),
                                body
                            );
                            let _ = stream.write_all(resp.as_bytes());
                            let _ = stream.flush();
                            let _ = stream.shutdown(std::net::Shutdown::Write);
                        }
                        Err(ref err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self { addr, stop }
        }

        fn url(&self) -> String {
            format!("http://{}", self.addr)
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = TcpStream::connect(self.addr);
        }
    }

    #[test]
    fn secret_store_round_trip_restores_login_and_logout_clears() {
        let server = TestServer::start();
        let store = Arc::new(MemSecretStore::default());
        let dir = tempfile::tempdir().expect("tempdir");
        let db1 = dir.path().join("one.db");
        let client = crate::new_wxlike_client_with_secrets(
            server.url(),
            db1.display().to_string(),
            Box::new(SharedStore(store.clone())),
        )
        .expect("client");
        client
            .login("alice".to_string(), "pw".to_string())
            .expect("login");
        assert!(client.session_persistence_error().is_none());
        let stored = store
            .get(SESSION_SECRET_KEY.to_string())
            .expect("secret stored");
        let text = String::from_utf8(stored).expect("json");
        assert!(text.contains("access-secret-xyz-123"));
        assert!(text.contains("refresh-secret-abc-456"));
        assert!(text.contains("\"server\":"));
        // token 不得以明文写进本地 SQLite（OS 密钥才是唯一落点）。
        let db_bytes = std::fs::read(&db1).expect("read sqlite");
        let db_text = String::from_utf8_lossy(&db_bytes);
        assert!(!db_text.contains("access-secret-xyz-123"));
        assert!(!db_text.contains("refresh-secret-abc-456"));
        drop(client);

        let db2 = dir.path().join("two.db");
        let restored = crate::new_wxlike_client_with_secrets(
            server.url(),
            db2.display().to_string(),
            Box::new(SharedStore(store.clone())),
        )
        .expect("restored client");
        assert!(restored.restore_session().expect("restore"));
        assert_eq!(restored.session().user_id, "alice");
        assert!(restored.session().signed_in);
        assert_eq!(
            restored.session_token().as_deref(),
            Some("access-secret-xyz-123")
        );
        assert_eq!(
            restored.session_refresh_token().as_deref(),
            Some("refresh-secret-abc-456")
        );
        assert_eq!(restored.session_expires_at(), Some(1893456000000));

        let result = restored.refresh_session().expect("refresh");
        assert!(result.refreshed, "refresh should succeed: {}", result.error);
        let rotated = String::from_utf8(
            store
                .get(SESSION_SECRET_KEY.to_string())
                .expect("rotated secret"),
        )
        .expect("utf8");
        assert!(rotated.contains("rotated-access-2"));
        assert!(rotated.contains("rotated-refresh-2"));
        assert!(!rotated.contains("refresh-secret-abc-456"));

        restored.logout().expect("logout");
        assert!(store.get(SESSION_SECRET_KEY.to_string()).is_none());
        assert!(!restored.session().signed_in);
    }

    #[test]
    fn persist_session_now_migrates_legacy_memory_session() {
        let server = TestServer::start();
        let store = Arc::new(MemSecretStore::default());
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("legacy.db");
        let client = crate::new_wxlike_client_with_secrets(
            server.url(),
            db.display().to_string(),
            Box::new(SharedStore(store.clone())),
        )
        .expect("client");
        client
            .login("alice".to_string(), "pw".to_string())
            .expect("login");
        // 模拟旧壳路径：OS 密钥端口暂时没有条目（旧 Keychain/Keystore 单独保存）。
        store.delete(SESSION_SECRET_KEY.to_string());
        assert!(store.get(SESSION_SECRET_KEY.to_string()).is_none());
        client.persist_session_now().expect("migrate persist");
        assert!(store.get(SESSION_SECRET_KEY.to_string()).is_some());
        drop(client);

        let restored = crate::new_wxlike_client_with_secrets(
            server.url(),
            db.display().to_string(),
            Box::new(SharedStore(store.clone())),
        )
        .expect("restored client");
        assert!(restored.restore_session().expect("restore migrated"));
        assert_eq!(restored.session().user_id, "alice");
        assert!(restored.session().signed_in);
    }

    #[test]
    fn corrupted_secret_is_rejected_and_deleted() {
        let server = TestServer::start();
        let store = Arc::new(MemSecretStore::default());
        store.put(SESSION_SECRET_KEY.to_string(), b"not-json".to_vec());
        let dir = tempfile::tempdir().expect("tempdir");
        let client = crate::new_wxlike_client_with_secrets(
            server.url(),
            dir.path().join("bad.db").display().to_string(),
            Box::new(SharedStore(store.clone())),
        )
        .expect("client");
        let err = client.restore_session().expect_err("corrupt rejected");
        assert!(err.to_string().contains("拒绝恢复"));
        assert!(store.get(SESSION_SECRET_KEY.to_string()).is_none());
        assert!(!client.session().signed_in);
    }

    #[test]
    fn persistence_failure_is_reported_but_login_stays_in_memory() {
        let server = TestServer::start();
        let store = Arc::new(MemSecretStore::default());
        store.fail_put.store(true, Ordering::SeqCst);
        let dir = tempfile::tempdir().expect("tempdir");
        let client = crate::new_wxlike_client_with_secrets(
            server.url(),
            dir.path().join("fail.db").display().to_string(),
            Box::new(SharedStore(store.clone())),
        )
        .expect("client");
        client
            .login("alice".to_string(), "pw".to_string())
            .expect("login in memory");
        assert!(client.session().signed_in);
        assert!(client.session_persistence_error().is_some());
    }
}
