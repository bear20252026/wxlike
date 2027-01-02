//! WP-12 pre-key directory: `POST`/`GET /api/keys`.
//!
//! The protocol needs a place where a caller can find a peer's Olm identity
//! key plus a *fresh* one-time key. The one-time part is the whole point of
//! X3DH-style handshakes: every claim must hand out a different key, or two
//! callers starting sessions with the same person silently share secrets. So
//! `GET /api/keys/{user_id}` **claims**: it pops one key from the stored bundle
//! in a transaction and never returns it again. A bundle that runs dry returns
//! an empty `one_time_keys` list — the caller retries after the owner tops up
//! (`Crypto::bundle_refilled` exists for exactly that).
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 `crate::domain::identity::repo::keys`。

use crate::error::{PlatformError, Result};
use crate::validate;
use crate::Platform;
use wxlike_core::e2ee::PreKeyBundle;

use super::repo::keys::{
    bundle_row, claim_bundle_row, identity_for, shares_group, update_otks, upsert_bundle,
};

/// Sanity cap: nobody needs more one-time keys published than this.
const MAX_PUBLISHED_OTKS: usize = 256;

/// `otks` column format: one JSON array entry per key, stored as
/// `[key, signature]` pairs so a claim pops the two halves atomically.
/// Entries from pre-signature databases are plain strings; they map to
/// `(key, "")` and — being unverifiable — are rejected downstream (fail
/// closed), which is the intended fate of legacy unsigned bundles.
fn serialize_otk_pairs(bundle: &PreKeyBundle) -> Result<String> {
    let pairs: Vec<[String; 2]> = bundle
        .one_time_keys
        .iter()
        .zip(&bundle.one_time_key_signatures)
        .map(|(k, s)| [k.clone(), s.clone()])
        .collect();
    Ok(serde_json::to_string(&pairs)?)
}

fn parse_otk_pairs(json: &str) -> Result<Vec<(String, String)>> {
    let raw: Vec<serde_json::Value> = serde_json::from_str(json)?;
    Ok(raw
        .into_iter()
        .map(|v| match v {
            serde_json::Value::Array(pair) => (
                pair.first()
                    .and_then(|x| x.as_str())
                    .unwrap_or_default()
                    .to_string(),
                pair.get(1)
                    .and_then(|x| x.as_str())
                    .unwrap_or_default()
                    .to_string(),
            ),
            serde_json::Value::String(key) => (key, String::new()),
            _ => (String::new(), String::new()),
        })
        .collect())
}

impl Platform {
    /// Upserts the caller's pre-key bundle. Replaces whatever was there: a
    /// re-publish invalidates all previously stored one-time keys, which is
    /// the right thing when the device lost its account state.
    pub async fn publish_keys(&self, user_id: &str, bundle: &PreKeyBundle) -> Result<()> {
        if bundle.user_id != user_id {
            return Err(PlatformError::Forbidden);
        }
        if bundle.identity.is_empty() || bundle.identity.len() > 128 {
            return Err(PlatformError::BadInput("identity key malformed"));
        }
        if bundle.one_time_keys.len() > MAX_PUBLISHED_OTKS {
            return Err(PlatformError::BadInput("too many one-time keys"));
        }
        for key in &bundle.one_time_keys {
            if key.is_empty() || key.len() > 128 {
                return Err(PlatformError::BadInput("one-time key malformed"));
            }
        }
        // Directory hygiene (AR-1/C-1): every stored bundle must be a real,
        // self-signed key set. The server cannot prove *ownership* (that is
        // the client-side `encrypt_dm` verification), but it can refuse to
        // store junk — garbage keys would make the user unreachable, and an
        // unsigned bundle would be dead weight: senders reject it anyway.
        if bundle.validate_shape().is_err() {
            return Err(PlatformError::BadInput(
                "bundle keys are not valid curve points",
            ));
        }
        bundle
            .verify_signature()
            .map_err(|_| PlatformError::BadInput("bundle is not signed by its identity key"))?;
        let otks = serialize_otk_pairs(bundle)?;
        let c = self.db().acquire();
        upsert_bundle(
            &c,
            user_id,
            &bundle.identity,
            &bundle.identity_signing,
            &bundle.signature,
            &otks,
            wxlike_core::types::now_ms() as i64,
        )
        .await?;
        Ok(())
    }

    /// 认领关系校验（AR-2/H-4）：本人、好友、或同群（未解散）成员。
    ///
    /// 预密钥是"能给我发消息的人"才需要的东西——把认领限定在已有关系内，
    /// 陌生账号就不能把库存领空。同群但非好友的成员也要能领：群聊的
    /// sender key 走 1:1 Olm 通道分发。
    ///
    /// 双向 blocks 一律 fail-closed（issue #634 P1-6）：任一方拉黑对方都不得
    /// 消耗目标 OTK，即使曾是好友/同群；已解散群由 `shares_group` 排除。
    pub async fn may_claim_keys_of(&self, caller: &str, target: &str) -> Result<bool> {
        if caller == target {
            return Ok(true);
        }
        // #684 3B-2f：好友/拉黑事实经关系事实端口（server RelationsService 注入）。
        if self.rel_is_blocked(caller, target).await? || self.rel_is_blocked(target, caller).await?
        {
            return Ok(false);
        }
        if self.rel_are_friends(caller, target).await? {
            return Ok(true);
        }
        let c = self.db().acquire();
        shares_group(&c, caller, target).await
    }

    /// 对方当前发布的身份公钥（秘密聊天安全码用；不消费一次性密钥）。
    pub async fn public_identity(&self, user_id: &str) -> Result<Option<String>> {
        let c = self.db().acquire();
        identity_for(&c, user_id).await
    }

    /// The caller's own bundle as stored (no claim). Lets a client see how
    /// many one-time keys it still has published and decide to top up.
    pub async fn own_keys(&self, user_id: &str) -> Result<PreKeyBundle> {
        let c = self.db().acquire();
        match bundle_row(&c, user_id).await? {
            Some(row) => {
                let pairs = parse_otk_pairs(&row.otks)?;
                Ok(PreKeyBundle {
                    user_id: user_id.to_string(),
                    identity: row.identity,
                    identity_signing: row.identity_signing,
                    signature: row.signature,
                    one_time_keys: pairs.iter().map(|(k, _)| k.clone()).collect(),
                    one_time_key_signatures: pairs.iter().map(|(_, s)| s.clone()).collect(),
                })
            }
            None => Ok(PreKeyBundle {
                user_id: user_id.to_string(),
                identity: String::new(),
                identity_signing: String::new(),
                signature: String::new(),
                one_time_keys: Vec::new(),
                one_time_key_signatures: Vec::new(),
            }),
        }
    }

    /// Pops one one-time key for `user_id` and returns it as a single-key
    /// bundle. `None` = the user published nothing; an empty `one_time_keys`
    /// = published but drained (the owner must top up).
    pub async fn claim_key(&self, user_id: &str) -> Result<Option<PreKeyBundle>> {
        let user_id = validate::id(user_id)?;
        let now = wxlike_core::types::now_ms() as i64;
        // 读-弹-写必须在**同一事务**内：PG 下 `claim_bundle_row` 的
        // `SELECT ... FOR UPDATE` 锁住目标行，并发认领串行化，后到者读到
        // 前者提交后的最新数组；SQLite 由 `Db::with_tx` 持有的互斥锁串行化。
        // 旧实现用池句柄 `acquire()` 无事务无行锁，PG 并发会把同一把 OTK
        // 发给多个调用方（issue #634 P0-3）。
        self.db()
            .with_tx(move |c| async move {
                let Some(row) = claim_bundle_row(&c, user_id).await? else {
                    return Ok(None);
                };
                let mut pairs = parse_otk_pairs(&row.otks)?;
                let claimed = pairs.pop().unwrap_or_default();
                update_otks(&c, user_id, &serde_json::to_string(&pairs)?, now).await?;
                Ok(Some(PreKeyBundle {
                    user_id: user_id.to_string(),
                    identity: row.identity,
                    identity_signing: row.identity_signing,
                    signature: row.signature,
                    one_time_keys: if claimed.0.is_empty() {
                        Vec::new()
                    } else {
                        vec![claimed.0]
                    },
                    one_time_key_signatures: if claimed.1.is_empty() {
                        Vec::new()
                    } else {
                        vec![claimed.1]
                    },
                }))
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PlatformOptions;
    use wxlike_core::e2ee::{Crypto, Device};

    /// P0-3（issue #634）：并发认领同一批 OTK 时，读-弹-写在同一事务内串行化，
    /// 32 个并发认领拿到的 32 把 OTK 必须互不相同；库存耗尽后不再重复发放。
    /// SQLite 由 `Db::with_tx` 互斥锁串行化；PG 路径由 `FOR UPDATE` 行锁保证。
    #[tokio::test]
    async fn concurrent_claims_never_share_an_otk() {
        let platform = std::sync::Arc::new(
            Platform::in_memory_with(PlatformOptions::default()).expect("in-memory platform"),
        );
        // publish_keys 受 users(id) 外键约束：先注册得到真实 user_id，键包与认领都用它。
        let alice = platform.register("alice", "pw123456").await.unwrap();
        let bundle = Crypto::new(Device::new()).bundle_limited(&alice, 32);
        // 新设备首批生成 PREKEY_BATCH（20）把 OTK；按实际发布数并发认领，
        // 保证每个线程都应拿到一把，且恰好在最后一刻耗尽。
        let published = bundle.one_time_keys.len();
        assert!(published >= 2, "fresh device must publish several OTKs");
        assert!(
            platform.claim_key(&alice).await.unwrap().is_none(),
            "未发布键包时认领返回 None"
        );
        platform.publish_keys(&alice, &bundle).await.unwrap();

        let mut handles = Vec::new();
        for _ in 0..published {
            let p = platform.clone();
            let uid = alice.clone();
            handles.push(std::thread::spawn(move || {
                crate::test_block_on(async move {
                    p.claim_key(&uid)
                        .await
                        .expect("claim must not error")
                        .and_then(|b| b.one_time_keys.into_iter().next())
                })
            }));
        }
        let mut claimed = Vec::new();
        for h in handles {
            claimed.push(
                h.join()
                    .expect("claim worker panicked")
                    .expect("each claim pops one OTK"),
            );
        }
        let unique: std::collections::HashSet<&String> = claimed.iter().collect();
        assert_eq!(
            unique.len(),
            published,
            "concurrent claims must hand out distinct OTKs"
        );

        let drained = platform
            .claim_key(&alice)
            .await
            .unwrap()
            .expect("bundle row remains");
        assert!(
            drained.one_time_keys.is_empty(),
            "a drained bundle reports no OTK instead of re-handing one"
        );
    }

    #[tokio::test]
    async fn publish_rejects_malformed_bundles() {
        let p = Platform::in_memory().unwrap();
        let alice = p.register("alice", "pw123456").await.unwrap();
        let base = Crypto::new(Device::new()).bundle_limited(&alice, 1);
        let mut wrong_user = base.clone();
        wrong_user.user_id = "other".into();
        assert!(matches!(
            p.publish_keys(&alice, &wrong_user).await,
            Err(PlatformError::Forbidden)
        ));
        let mut empty_identity = base.clone();
        empty_identity.identity.clear();
        assert!(matches!(
            p.publish_keys(&alice, &empty_identity).await,
            Err(PlatformError::BadInput(_))
        ));
        let mut too_many = base.clone();
        too_many.one_time_keys = vec!["k".into(); MAX_PUBLISHED_OTKS + 1];
        assert!(matches!(
            p.publish_keys(&alice, &too_many).await,
            Err(PlatformError::BadInput(_))
        ));
        let mut bad_key = base.clone();
        bad_key.one_time_keys = vec![String::new()];
        bad_key.one_time_key_signatures = vec![String::new()];
        assert!(matches!(
            p.publish_keys(&alice, &bad_key).await,
            Err(PlatformError::BadInput(_))
        ));
        let mut bad_shape = base.clone();
        bad_shape.identity = "AA".into();
        assert!(matches!(
            p.publish_keys(&alice, &bad_shape).await,
            Err(PlatformError::BadInput(_))
        ));
    }

    #[tokio::test]
    async fn legacy_otk_rows_and_absent_bundle_are_handled() {
        let parsed = parse_otk_pairs(r#"["legacy-key", 42]"#).unwrap();
        assert_eq!(
            parsed,
            vec![
                ("legacy-key".to_string(), String::new()),
                (String::new(), String::new()),
            ]
        );
        let p = Platform::in_memory().unwrap();
        assert!(p.may_claim_keys_of("alice", "alice").await.unwrap());
        let empty = p.own_keys("ghost").await.unwrap();
        assert!(empty.identity.is_empty());
        assert!(empty.one_time_keys.is_empty());
    }
}
