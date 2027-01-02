//! Apple Push Notification service (APNs) provider.
//!
//! Credentials are supplied by the deployment environment (never embedded):
//!
//! * `WXLIKE_APNS_KEY_P8` (inline PKCS#8 PEM, `\n` escapes allowed) or
//!   `WXLIKE_APNS_KEY_PATH` (path to the `.p8` file);
//! * `WXLIKE_APNS_KEY_ID` — Key ID from the Apple developer portal;
//! * `WXLIKE_APNS_TEAM_ID` — Team ID;
//! * `WXLIKE_APNS_TOPIC` — app bundle id;
//! * `WXLIKE_APNS_ENDPOINT` — optional; defaults to `https://api.push.apple.com`;
//! * `WXLIKE_APNS_CURL_BIN` — optional curl executable (defaults to `curl`).
//!
//! APNs speaks HTTP/2 only. The workspace's offline dependency set has no `h2`
//! crate, so transport is delegated to the system `curl` binary (which links
//! nghttp2 and is present in the server image). The ES256 provider JWT is
//! signed in-process with `ring`; it never leaves this process except on the
//! TLS-protected request to Apple. The payload carries only sender identity and
//! conversation id — never message text, matching the crate-wide rule.

use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use base64::Engine as _;
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use tokio::io::AsyncWriteExt as _;
use tokio::process::{Child, Command};

use crate::PushPayload;

pub const APNS_KEY_P8_ENV: &str = "WXLIKE_APNS_KEY_P8";
pub const APNS_KEY_PATH_ENV: &str = "WXLIKE_APNS_KEY_PATH";
pub const APNS_KEY_ID_ENV: &str = "WXLIKE_APNS_KEY_ID";
pub const APNS_TEAM_ID_ENV: &str = "WXLIKE_APNS_TEAM_ID";
pub const APNS_TOPIC_ENV: &str = "WXLIKE_APNS_TOPIC";
pub const APNS_ENDPOINT_ENV: &str = "WXLIKE_APNS_ENDPOINT";
pub const APNS_CURL_BIN_ENV: &str = "WXLIKE_APNS_CURL_BIN";

const DEFAULT_APNS_ENDPOINT: &str = "https://api.push.apple.com";
const APNS_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// Apple rejects provider tokens older than one hour; refresh well before that.
const JWT_MAX_AGE_SECS: u64 = 40 * 60;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PushKind {
    Alert,
    Voip,
}

/// APNs HTTP/2 provider over curl + in-process ES256 provider token.
pub struct ApnsProvider {
    kind: PushKind,
    key_id: String,
    team_id: String,
    topic: String,
    endpoint: String,
    curl_bin: String,
    key_pkcs8: Vec<u8>,
    jwt: Mutex<Option<(u64, String)>>,
}

impl ApnsProvider {
    /// `None` when any required credential is absent/invalid (fail-closed:
    /// the server routes iOS devices to Noop until real credentials exist).
    pub fn from_env() -> Option<Self> {
        Self::from_env_with(&|name| std::env::var(name).ok())
    }

    /// VoIP pushes (CallKit) share the Apple key/team/key id but target
    /// `<bundle>.voip` with `apns-push-type: voip`.
    pub fn voip_from_env() -> Option<Self> {
        Self::from_env_with_kind(&|name| std::env::var(name).ok(), PushKind::Voip)
    }

    fn from_env_with<F>(lookup: &F) -> Option<Self>
    where
        F: Fn(&str) -> Option<String>,
    {
        Self::from_env_with_kind(lookup, PushKind::Alert)
    }

    fn from_env_with_kind<F>(lookup: &F, kind: PushKind) -> Option<Self>
    where
        F: Fn(&str) -> Option<String>,
    {
        let key_id = non_empty(lookup(APNS_KEY_ID_ENV))?;
        let team_id = non_empty(lookup(APNS_TEAM_ID_ENV))?;
        let base_topic = non_empty(lookup(APNS_TOPIC_ENV))?;
        let topic = match kind {
            PushKind::Alert => base_topic,
            PushKind::Voip => format!("{base_topic}.voip"),
        };
        let pem = match non_empty(lookup(APNS_KEY_P8_ENV)) {
            Some(pem) => pem.replace("\\n", "\n"),
            None => {
                let path = non_empty(lookup(APNS_KEY_PATH_ENV))?;
                std::fs::read_to_string(&path)
                    .map_err(|err| eprintln!("[push] APNs key file unreadable: {err}"))
                    .ok()?
            }
        };
        let key_pkcs8 = decode_pem_pkcs8(&pem)
            .map_err(|err| eprintln!("[push] APNs key rejected: {err}"))
            .ok()?;
        // Validate the key once at startup rather than only on the first send.
        let rng = SystemRandom::new();
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &key_pkcs8, &rng)
            .map_err(|err| eprintln!("[push] APNs key rejected: {err}"))
            .ok()?;
        let endpoint = non_empty(lookup(APNS_ENDPOINT_ENV))
            .unwrap_or_else(|| DEFAULT_APNS_ENDPOINT.to_string());
        let curl_bin = non_empty(lookup(APNS_CURL_BIN_ENV)).unwrap_or_else(|| "curl".to_string());
        Some(Self {
            kind,
            key_id,
            team_id,
            topic,
            endpoint,
            curl_bin,
            key_pkcs8,
            jwt: Mutex::new(None),
        })
    }

    #[cfg(test)]
    fn for_test(key_pkcs8: Vec<u8>, endpoint: &str, curl_bin: &str) -> Self {
        Self {
            kind: PushKind::Alert,
            key_id: "TESTKEY123".into(),
            team_id: "TESTTEAM12".into(),
            topic: "com.wxlike.mobile".into(),
            endpoint: endpoint.trim_end_matches('/').to_string(),
            curl_bin: curl_bin.to_string(),
            key_pkcs8,
            jwt: Mutex::new(None),
        }
    }

    fn url_of(&self, device_token: &str) -> String {
        format!(
            "{}/3/device/{}",
            self.endpoint.trim_end_matches('/'),
            device_token
        )
    }

    fn provider_jwt(&self) -> anyhow::Result<String> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| anyhow::anyhow!("system clock before unix epoch: {e}"))?
            .as_secs();
        if let Some((iat, token)) = self
            .jwt
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            if now.saturating_sub(*iat) < JWT_MAX_AGE_SECS {
                return Ok(token.clone());
            }
        }
        let header = serde_json::json!({"alg": "ES256", "kid": self.key_id});
        let claims = serde_json::json!({"iss": self.team_id, "iat": now});
        let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let signing_input = format!(
            "{}.{}",
            b64.encode(serde_json::to_vec(&header)?),
            b64.encode(serde_json::to_vec(&claims)?)
        );
        let rng = SystemRandom::new();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &self.key_pkcs8, &rng)
            .map_err(|e| anyhow::anyhow!("invalid APNs key: {e}"))?;
        let sig = key
            .sign(&rng, signing_input.as_bytes())
            .map_err(|e| anyhow::anyhow!("APNs JWT sign failed: {e}"))?;
        let token = format!("{signing_input}.{}", b64.encode(sig.as_ref()));
        self.jwt
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .replace((now, token.clone()));
        Ok(token)
    }

    /// The exact JSON pushed. `aps.alert` only reveals the sender identity and
    /// a generic new-message hint; the body text is unreachable from here.
    fn payload_json(payload: &PushPayload) -> serde_json::Value {
        let body = match payload.count {
            Some(count) if count > 1 => format!("发来 {count} 条消息"),
            _ => "发来一条消息".to_string(),
        };
        serde_json::json!({
            "aps": {
                "alert": { "title": payload.from_user, "body": body },
                "sound": "default",
                "thread-id": payload.conv_id,
            },
            "from_user": payload.from_user,
            "conv_id": payload.conv_id,
        })
    }

    fn voip_payload_json(payload: &PushPayload) -> serde_json::Value {
        serde_json::json!({
            "aps": { "content-available": 1 },
            "type": "call.invite",
            "from_user": payload.from_user,
            "conv_id": payload.conv_id,
        })
    }

    fn command_args(&self, device_token: &str, jwt: &str) -> Vec<String> {
        vec![
            "--silent".into(),
            "--show-error".into(),
            "--fail-with-body".into(),
            "--http2".into(),
            "--max-time".into(),
            APNS_REQUEST_TIMEOUT.as_secs().to_string(),
            "--header".into(),
            format!("authorization: bearer {jwt}"),
            "--header".into(),
            format!("apns-topic: {}", self.topic),
            "--header".into(),
            match self.kind {
                PushKind::Alert => "apns-push-type: alert".into(),
                PushKind::Voip => "apns-push-type: voip".into(),
            },
            "--header".into(),
            "apns-priority: 10".into(),
            "--header".into(),
            "apns-expiration: 0".into(),
            "--header".into(),
            "content-type: application/json".into(),
            "--data-binary".into(),
            "@-".into(),
            "--write-out".into(),
            "\n%{http_code}".into(),
            self.url_of(device_token),
        ]
    }

    async fn send_once(&self, device_token: &str, payload: &PushPayload) -> anyhow::Result<()> {
        let token = device_token.trim();
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            anyhow::bail!("apns device token must be non-empty hex");
        }
        let jwt = self.provider_jwt()?;
        let json = match self.kind {
            PushKind::Alert => Self::payload_json(payload),
            PushKind::Voip => Self::voip_payload_json(payload),
        };
        let body = serde_json::to_vec(&json)?;
        let mut child: Child = Command::new(&self.curl_bin)
            .args(self.command_args(token, &jwt))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| anyhow::anyhow!("spawn curl for APNs failed: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(&body).await?;
            stdin.shutdown().await?;
        }
        let out = child.wait_with_output().await?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let (resp_body, status) = stdout
            .rsplit_once('\n')
            .map(|(body, code)| (body, code.trim()))
            .unwrap_or(("", stdout.trim()));
        if !out.status.success() || !status.starts_with('2') {
            anyhow::bail!(
                "apns curl failed (exit {:?}, status {status}): {resp_body} {}",
                out.status.code(),
                stderr.trim()
            );
        }
        Ok(())
    }
}

fn non_empty(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Decode an Apple `.p8` PKCS#8 PEM (`-----BEGIN PRIVATE KEY-----`).
fn decode_pem_pkcs8(pem: &str) -> anyhow::Result<Vec<u8>> {
    let mut body = String::new();
    let mut saw_begin = false;
    let mut saw_end = false;
    for line in pem.lines() {
        let line = line.trim();
        if line == "-----BEGIN PRIVATE KEY-----" {
            saw_begin = true;
            continue;
        }
        if line == "-----END PRIVATE KEY-----" {
            saw_end = true;
            continue;
        }
        if saw_begin && !saw_end {
            body.push_str(line);
        }
    }
    if !saw_begin || !saw_end {
        anyhow::bail!("expected PKCS#8 PEM private key (BEGIN/END PRIVATE KEY)");
    }
    base64::engine::general_purpose::STANDARD
        .decode(body.as_bytes())
        .map_err(|e| anyhow::anyhow!("invalid base64 in APNs key: {e}"))
}

#[async_trait]
impl crate::PushProvider for ApnsProvider {
    async fn send(&self, device_token: &str, payload: &PushPayload) -> anyhow::Result<()> {
        match tokio::time::timeout(APNS_REQUEST_TIMEOUT, self.send_once(device_token, payload))
            .await
        {
            Ok(result) => result,
            Err(_) => anyhow::bail!(
                "apns request timed out after {}s",
                APNS_REQUEST_TIMEOUT.as_secs()
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_key() -> Vec<u8> {
        let rng = SystemRandom::new();
        let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        doc.as_ref().to_vec()
    }

    #[test]
    fn env_gating_requires_complete_credentials() {
        let key = test_key();
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            base64::engine::general_purpose::STANDARD.encode(&key)
        );
        let full = |name: &str| -> Option<String> {
            match name {
                APNS_KEY_P8_ENV => Some(pem.clone()),
                APNS_KEY_ID_ENV => Some("KEY123".into()),
                APNS_TEAM_ID_ENV => Some("TEAM123".into()),
                APNS_TOPIC_ENV => Some("com.wxlike.mobile".into()),
                _ => None,
            }
        };
        assert!(ApnsProvider::from_env_with(&full).is_some());
        let no_topic = |name: &str| {
            if name == APNS_TOPIC_ENV {
                None
            } else {
                full(name)
            }
        };
        assert!(ApnsProvider::from_env_with(&no_topic).is_none());
        let bad_key = |name: &str| {
            if name == APNS_KEY_P8_ENV {
                Some("not a pem".into())
            } else {
                full(name)
            }
        };
        assert!(ApnsProvider::from_env_with(&bad_key).is_none());
    }

    #[test]
    fn provider_jwt_is_es256_with_kid_and_cached() {
        let p = ApnsProvider::for_test(test_key(), DEFAULT_APNS_ENDPOINT, "curl");
        let jwt = p.provider_jwt().unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let header: serde_json::Value = serde_json::from_slice(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(parts[0])
                .unwrap(),
        )
        .unwrap();
        assert_eq!(header["alg"], "ES256");
        assert_eq!(header["kid"], "TESTKEY123");
        let claims: serde_json::Value = serde_json::from_slice(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(parts[1])
                .unwrap(),
        )
        .unwrap();
        assert_eq!(claims["iss"], "TESTTEAM12");
        assert!(claims["iat"].as_u64().is_some());
        let sig = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(parts[2])
            .unwrap();
        assert_eq!(sig.len(), 64);
        assert_eq!(jwt, p.provider_jwt().unwrap(), "token must be cached");
    }

    #[test]
    fn payload_has_sender_identity_but_never_message_text() {
        let payload = PushPayload {
            from_user: "alice".into(),
            conv_id: "d-a~b".into(),
            count: Some(3),
        };
        let json = serde_json::to_string(&ApnsProvider::payload_json(&payload)).unwrap();
        assert!(json.contains("alice"));
        assert!(json.contains("d-a~b"));
        assert!(json.contains("3 条消息"));
        assert!(!json.contains("secret body"));
    }

    #[test]
    fn command_requires_http2_and_hardened_headers() {
        let p = ApnsProvider::for_test(test_key(), "https://api.push.apple.com", "curl");
        let args = p.command_args("abcd", "jwt");
        assert!(args.iter().any(|a| a == "--http2"));
        assert!(args.iter().any(|a| a == "apns-topic: com.wxlike.mobile"));
        assert!(args.iter().any(|a| a == "authorization: bearer jwt"));
        assert!(args.iter().any(|a| a == "--max-time"));
        assert_eq!(
            args.last().unwrap(),
            "https://api.push.apple.com/3/device/abcd"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn send_invokes_curl_http2_with_payload_on_stdin() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!(
            "wxlike-apns-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let args_file = dir.join("args.txt");
        let body_file = dir.join("body.json");
        let script = dir.join("fake-curl.sh");
        let script_text = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ncat > '{}'\nprintf '\\n200'\n",
            args_file.display(),
            body_file.display()
        );
        std::fs::write(&script, script_text).unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();
        let p = ApnsProvider::for_test(
            test_key(),
            "https://api.push.apple.com",
            script.to_str().unwrap(),
        );
        let payload = PushPayload {
            from_user: "alice".into(),
            conv_id: "d-a~b".into(),
            count: Some(2),
        };
        crate::PushProvider::send(&p, "abcd", &payload)
            .await
            .unwrap();
        let args = std::fs::read_to_string(&args_file).unwrap();
        let body = std::fs::read_to_string(&body_file).unwrap();
        assert!(args.contains("--http2"));
        assert!(args.contains("apns-topic: com.wxlike.mobile"));
        assert!(args.contains("https://api.push.apple.com/3/device/abcd"));
        assert!(body.contains("alice"));
        assert!(body.contains("d-a~b"));
        assert!(body.contains("2 条消息"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn voip_provider_uses_voip_topic_and_payload() {
        let key = test_key();
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            base64::engine::general_purpose::STANDARD.encode(&key)
        );
        let lookup = |name: &str| -> Option<String> {
            match name {
                APNS_KEY_P8_ENV => Some(pem.clone()),
                APNS_KEY_ID_ENV => Some("KEY123".into()),
                APNS_TEAM_ID_ENV => Some("TEAM123".into()),
                APNS_TOPIC_ENV => Some("com.wxlike.mobile".into()),
                _ => None,
            }
        };
        let p = ApnsProvider::from_env_with_kind(&lookup, PushKind::Voip).unwrap();
        let args = p.command_args("abcd", "jwt");
        assert!(args
            .iter()
            .any(|a| a == "apns-topic: com.wxlike.mobile.voip"));
        assert!(args.iter().any(|a| a == "apns-push-type: voip"));
        let json = serde_json::to_string(&ApnsProvider::voip_payload_json(&PushPayload {
            from_user: "alice".into(),
            conv_id: "d-a~b".into(),
            count: None,
        }))
        .unwrap();
        assert!(json.contains("call.invite"));
        assert!(json.contains("content-available"));
        assert!(json.contains("d-a~b"));
    }

    #[test]
    fn rejects_non_hex_device_tokens_before_spawning() {
        let p = ApnsProvider::for_test(test_key(), DEFAULT_APNS_ENDPOINT, "/nonexistent/curl");
        let payload = PushPayload {
            from_user: "a".into(),
            conv_id: "c".into(),
            count: None,
        };
        let err = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(crate::PushProvider::send(&p, "not a token", &payload))
            .unwrap_err();
        assert!(err.to_string().contains("hex"));
    }
}
