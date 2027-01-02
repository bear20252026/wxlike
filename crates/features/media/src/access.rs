//! Per-request read authorization and revocable short-lived links.
//!
//! Rules, in order: owner, a public reference, a direct user reference, or a
//! conversation/group reference confirmed by the injected audience port. The
//! SHA-256 address itself never satisfies any rule.

use std::sync::Arc;

use async_trait::async_trait;
use hmac::{Hmac, Mac as _};
use sha2::Sha256;
use wxlike_sqlstore::{params, Connection, OptionalExtension as _};

use crate::error::{MediaError, Result};
use crate::ids;
use crate::model::{Audience, ObjectRecord, Purpose, RefType};
use crate::MediaService;
pub(crate) use wxlike_core::secure::constant_time_eq;

type HmacSha256 = Hmac<Sha256>;
pub const SIGNED_URL_PREFIX: &str = "/api/v1/objects";

/// Membership facts owned by G02/G03. A fixture is acceptable while those
/// cards are in flight, but the production composition root must inject the
/// real checks; this crate never infers membership from an id.
#[async_trait]
pub trait AudiencePort: Send + Sync {
    async fn may_read_conversation(&self, user_id: &str, conv_id: &str) -> bool;
    async fn may_read_group(&self, user_id: &str, group_id: &str) -> bool;

    /// Conversations whose content the user may read. Used to project the file
    /// center without scanning names. The default returns nothing: an empty
    /// projection hides shared files rather than leaking them.
    async fn visible_conversations(&self, _user_id: &str) -> Vec<String> {
        Vec::new()
    }

    async fn visible_groups(&self, _user_id: &str) -> Vec<String> {
        Vec::new()
    }
}

pub struct AccessGrant {
    pub user_id: String,
    pub object: ObjectRecord,
    pub audience: Option<Audience>,
}

#[derive(serde::Serialize, Clone, Debug, PartialEq, Eq)]
pub struct SignedAccess {
    pub object_id: String,
    pub url: String,
    pub expires_at: i64,
    pub epoch: i64,
}

impl SignedAccess {
    /// The signature embedded in [`Self::url`], so callers can verify without
    /// parsing query strings themselves.
    pub fn signature(&self) -> String {
        self.url
            .rsplit_once("sig=")
            .map(|(_, sig)| sig.to_string())
            .unwrap_or_default()
    }
}

pub struct RefSpec<'a> {
    pub ref_type: RefType,
    pub ext_id: &'a str,
    pub owner: &'a str,
    pub audience: &'a Audience,
    pub purpose: Purpose,
}

pub async fn object_by_id_conn(c: &Connection, object_id: &str) -> Result<Option<ObjectRecord>> {
    Ok(c.query_row(
        "SELECT object_id, owner, size, digest, mime, status, access_epoch, created_at FROM media_object WHERE object_id = ?1",
        params![object_id],
        |row| {
            Ok(ObjectRecord {
                object_id: row.get(0)?,
                owner: row.get(1)?,
                size: row.get::<_, i64>(2)?.max(0) as u64,
                digest: row.get(3)?,
                mime: row.get(4)?,
                status: row.get(5)?,
                access_epoch: row.get(6)?,
                created_at: row.get(7)?,
            })
        },
    )
    .await
    .optional()?)
}

/// Insert a logical reference. The partial unique index makes a retried
/// message/file operation a no-op instead of a second retention count.
pub async fn add_ref_conn(
    c: &Connection,
    object_id: &str,
    spec: &RefSpec<'_>,
    now: i64,
) -> Result<()> {
    let ref_id = ids::opaque_id("ref");
    c.execute(
        "INSERT OR IGNORE INTO media_ref
            (ref_id, object_id, ref_type, ref_id_ext, owner, audience, purpose, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            ref_id,
            object_id,
            spec.ref_type.as_str(),
            spec.ext_id,
            spec.owner,
            spec.audience.key(),
            spec.purpose.as_str(),
            now
        ],
    )
    .await?;
    Ok(())
}

pub async fn remove_ref_conn(
    c: &Connection,
    object_id: &str,
    ref_type: RefType,
    ext_id: &str,
    now: i64,
) -> Result<usize> {
    Ok(c.execute(
        "UPDATE media_ref SET deleted_at = ?1 WHERE object_id = ?2 AND ref_type = ?3 AND ref_id_ext = ?4 AND deleted_at IS NULL",
        params![now, object_id, ref_type.as_str(), ext_id],
    )
    .await?)
}

async fn audiences_allow(port: &dyn AudiencePort, user_id: &str, audiences: &[String]) -> bool {
    for raw in audiences {
        let Ok(audience) = serde_json::from_str::<Audience>(raw) else {
            continue;
        };
        let allowed = match audience {
            Audience::Public => true,
            Audience::User { id } => id == user_id,
            Audience::Conversation { id } => port.may_read_conversation(user_id, &id).await,
            Audience::Group { id } => port.may_read_group(user_id, &id).await,
        };
        if allowed {
            return true;
        }
    }
    false
}

impl MediaService {
    pub async fn object(&self, object_id: &str) -> Result<ObjectRecord> {
        ids::validate_object_id(object_id)?;
        object_by_id_conn(&self.db.conn(), object_id)
            .await?
            .ok_or(MediaError::NotFound)
    }

    /// 该对象在任意未删除引用上登记的用途（取第一条）。语音发送用它做
    /// "purpose=voice 或 MIME=audio/*" 的二选一归属校验；没有引用时返回 `None`。
    /// 只读，不做鉴权——调用方已先通过 [`MediaService::object`] 拿到 owner。
    pub async fn object_purpose(&self, object_id: &str) -> Result<Option<Purpose>> {
        let raw: Option<String> = self
            .db
            .conn()
            .query_row(
                "SELECT purpose FROM media_ref WHERE object_id = ?1 AND deleted_at IS NULL LIMIT 1",
                params![object_id],
                |row| row.get::<_, String>(0),
            )
            .await
            .optional()?;
        match raw {
            Some(value) => Ok(Some(Purpose::parse(&value)?)),
            None => Ok(None),
        }
    }

    /// Authorize one read. A missing object, a foreign object and a revoked
    /// reference all surface as `NotFound`/`Forbidden` without leaking which.
    pub async fn authorize_read(&self, user_id: &str, object_id: &str) -> Result<AccessGrant> {
        ids::validate_object_id(object_id)?;
        let conn = self.db.conn();
        let Some(object) = object_by_id_conn(&conn, object_id).await? else {
            return Err(MediaError::NotFound);
        };
        if !object.ready() {
            return Err(MediaError::NotFound);
        }
        let audiences: Vec<String> = {
            let mut stmt = conn.prepare(
                "SELECT audience FROM media_ref WHERE object_id = ?1 AND deleted_at IS NULL",
            )?;
            let rows = stmt
                .query_map(params![object_id], |row| row.get(0))
                .await?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        if object.owner == user_id {
            return Ok(AccessGrant {
                user_id: user_id.to_string(),
                object,
                audience: None,
            });
        }
        if audiences_allow(self.audience.as_ref(), user_id, &audiences).await {
            return Ok(AccessGrant {
                user_id: user_id.to_string(),
                object,
                audience: None,
            });
        }
        Err(MediaError::Forbidden)
    }

    /// Issue a short-lived signature. The epoch makes revocation immediate:
    /// bumping it invalidates every link minted before the change.
    pub async fn download_authorize(&self, user_id: &str, object_id: &str) -> Result<SignedAccess> {
        let grant = self.authorize_read(user_id, object_id).await?;
        let ttl = self.config.signed_url_ttl_ms.max(1);
        let exp = crate::db::now_ms() + ttl;
        let epoch = grant.object.access_epoch;
        let sig = self.signature(object_id, epoch, exp);
        let url = format!("{SIGNED_URL_PREFIX}/{object_id}?exp={exp}&epoch={epoch}&sig={sig}");
        Ok(SignedAccess {
            object_id: object_id.to_string(),
            url,
            expires_at: exp,
            epoch,
        })
    }

    /// #683 校验平台头像对象：存在、`ready`、属主匹配、MIME 为 `image/*`，
    /// 并幂等登记 `Audience::Public` 头像引用（替代旧 platform `media.public=1`：
    /// 好友经 `POST /api/v1/objects/{id}/access` 取短期签名 URL 读取）。
    /// 返回 `(object_id, mime, size)`。
    pub async fn verify_avatar_object(
        &self,
        owner: &str,
        object_id: &str,
    ) -> Result<(String, String, u64)> {
        let (object_id, mime, size) = self.verify_owned_object(owner, object_id, true).await?;
        let spec = RefSpec {
            ref_type: RefType::Avatar,
            ext_id: owner,
            owner,
            audience: &Audience::Public,
            purpose: Purpose::Avatar,
        };
        add_ref_conn(&self.db.conn(), &object_id, &spec, crate::db::now_ms()).await?;
        Ok((object_id, mime, size))
    }

    /// #683 校验对象存在、`ready`、属主匹配；`require_image=true` 时额外要求
    /// `image/*` MIME（状态背景 / 视频状态等平台域场景）。只读，不写引用。
    pub async fn verify_owned_object(
        &self,
        owner: &str,
        object_id: &str,
        require_image: bool,
    ) -> Result<(String, String, u64)> {
        ids::validate_object_id(object_id)?;
        let object = object_by_id_conn(&self.db.conn(), object_id)
            .await?
            .ok_or(MediaError::NotFound)?;
        if !object.ready() {
            return Err(MediaError::NotFound);
        }
        if object.owner != owner {
            return Err(MediaError::Forbidden);
        }
        if require_image && !object.mime.starts_with("image/") {
            return Err(MediaError::bad("media content type not allowed"));
        }
        Ok((object.object_id, object.mime, object.size))
    }

    pub async fn verify_signed(
        &self,
        object_id: &str,
        exp: i64,
        epoch: i64,
        sig: &str,
        now: i64,
    ) -> Result<ObjectRecord> {
        let object = self.object(object_id).await?;
        if now > exp || epoch != object.access_epoch {
            return Err(MediaError::Gone("access link expired or revoked".into()));
        }
        let expected = self.signature(object_id, epoch, exp);
        if constant_time_eq(sig.as_bytes(), expected.as_bytes()) {
            Ok(object)
        } else {
            Err(MediaError::Forbidden)
        }
    }

    pub async fn revoke_object_access(&self, owner_id: &str, object_id: &str) -> Result<i64> {
        let conn = self.db.conn();
        let changed = conn
            .execute(
                "UPDATE media_object SET access_epoch = access_epoch + 1 WHERE object_id = ?1 AND owner = ?2 AND status = 'ready'",
                params![object_id, owner_id],
            )
            .await?;
        if changed == 0 {
            return Err(MediaError::NotFound);
        }
        Ok(object_by_id_conn(&conn, object_id)
            .await?
            .map(|row| row.access_epoch)
            .unwrap_or_default())
    }

    fn signature(&self, object_id: &str, epoch: i64, exp: i64) -> String {
        let key = &self.config.signing_key;
        let Ok(mut mac) = HmacSha256::new_from_slice(key) else {
            // HMAC 接受任意长度密钥；不可达错误按空签名 fail-closed。
            return String::new();
        };
        mac.update(format!("media-access:v1:{object_id}:{epoch}:{exp}").as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    pub fn rotate_signing_key(&mut self, key: impl AsRef<[u8]>) {
        self.config.signing_key = key.as_ref().to_vec();
    }

    pub fn signing_key_len(&self) -> usize {
        self.config.signing_key.len()
    }

    pub fn audience_port(&self) -> Arc<dyn AudiencePort> {
        Arc::clone(&self.audience)
    }
}
