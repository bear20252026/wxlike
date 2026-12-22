//! 收藏读取域：`POST /api/v1/favorites/actions/favorite.list` 与 `favorite.search`。
//!
//! 由 `client/mod.rs` 按职责机械拆出；方法签名、`#[uniffi::export]` 与导出面不变。
//!
//! 迁移自 Android 壳侧 `AndroidHttpFavoritesGateway`（issue #685 下线重复 HTTP 胶水）：
//! 传输与错误分类统一走 FFI `self.http()`（自动带当前 access token）与 [`classify`]，
//! 401 由 Kotlin 侧 `SessionExecutor.withSessionRetry` 捕获 `CoreFailure.Unauthorized`
//! → 统一 FFI `refresh_session()` → 重试原请求恰好一次。
//!
//! 收藏"写入"仍由既有 `favorite_message`（`favorite.message.add`）在聊天页完成；
//! 本模块只负责收藏选择/发送页的读取与搜索。

use super::panic_guard::catch_result;
use super::*;
use crate::types::FfiFavoriteRecord;

fn fav_str(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// 单条服务端 `FavoriteRecord` → FFI 记录，字段回退口径与旧 Android 网关一致：
/// - `title`：`text` 非空否则 `snapshot_label` 否则 `kind` 否则 `"未命名收藏"`；
/// - `source`：`source_conv` 非空否则 `source_kind`；
/// - `date_ms`：`sent_at_ms` 否则 `created_at` 否则 0；
/// - `thumbnail_label`：`kind` 否则 `"收藏"`。
fn map_favorite_record(record: &Value) -> FfiFavoriteRecord {
    let kind = fav_str(record, "kind");
    let text = fav_str(record, "text");
    let snapshot_label = fav_str(record, "snapshot_label");
    let source_conv = fav_str(record, "source_conv");
    let source_kind = fav_str(record, "source_kind");

    let title = if !text.is_empty() {
        text
    } else if !snapshot_label.is_empty() {
        snapshot_label
    } else if !kind.is_empty() {
        kind.clone()
    } else {
        "未命名收藏".to_string()
    };
    let source = if !source_conv.is_empty() {
        source_conv.clone()
    } else {
        source_kind
    };
    let date_ms = record
        .get("sent_at_ms")
        .and_then(Value::as_i64)
        .or_else(|| record.get("created_at").and_then(Value::as_i64))
        .unwrap_or(0);
    let thumbnail_label = if !kind.is_empty() {
        kind.clone()
    } else {
        "收藏".to_string()
    };

    FfiFavoriteRecord {
        id: fav_str(record, "id"),
        title,
        source,
        sender: fav_str(record, "sender"),
        date_ms,
        kind,
        media_id: fav_str(record, "media_id"),
        source_conv,
        source_msg_id: fav_str(record, "source_msg_id"),
        thumbnail_label,
    }
}

/// `{items: [FavoriteRecord]}` → FFI 记录列表；缺 `items` 或非数组时为空列表。
fn map_favorite_items(value: &Value) -> Vec<FfiFavoriteRecord> {
    value
        .get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    if item.is_object() {
                        Some(map_favorite_record(item))
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

#[uniffi::export]
impl WxlikeClient {
    /// 最近使用/全量收藏列表：`POST /api/v1/favorites/actions/favorite.list`，body `{limit}`。
    pub fn favorite_list(&self, limit: i64) -> Result<Vec<FfiFavoriteRecord>, WxlikeError> {
        catch_result(|| {
            let body = json!({ "limit": limit });
            let reply = self
                .http()
                .expect_json(
                    "POST",
                    "/api/v1/favorites/actions/favorite.list",
                    Some(&body),
                )
                .map_err(|err| classify(&err))?;
            Ok(map_favorite_items(&reply))
        })
    }

    /// 关键字搜索收藏：`POST /api/v1/favorites/actions/favorite.search`，body `{q, limit}`。
    pub fn favorite_search(
        &self,
        query: String,
        limit: i64,
    ) -> Result<Vec<FfiFavoriteRecord>, WxlikeError> {
        catch_result(|| {
            let body = json!({ "q": query, "limit": limit });
            let reply = self
                .http()
                .expect_json(
                    "POST",
                    "/api/v1/favorites/actions/favorite.search",
                    Some(&body),
                )
                .map_err(|err| classify(&err))?;
            Ok(map_favorite_items(&reply))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_falls_back_text_snapshot_kind_then_default() {
        let text = map_favorite_record(
            &json!({"text": "正文", "snapshot_label": "标签", "kind": "image"}),
        );
        assert_eq!(text.title, "正文");

        let snapshot = map_favorite_record(&json!({"snapshot_label": "快照标签", "kind": "image"}));
        assert_eq!(snapshot.title, "快照标签");

        let kind_only = map_favorite_record(&json!({"kind": "voice"}));
        assert_eq!(kind_only.title, "voice");

        let empty = map_favorite_record(&json!({}));
        assert_eq!(empty.title, "未命名收藏");
    }

    #[test]
    fn source_date_and_thumbnail_fallbacks() {
        let full = map_favorite_record(&json!({
            "id": "f1",
            "source_conv": "conv-1",
            "source_kind": "chat",
            "sender": "alice",
            "sent_at_ms": 1_700_000_000_000_i64,
            "created_at": 1_600_000_000_000_i64,
            "kind": "image",
            "media_id": "m1",
            "source_msg_id": "msg-1"
        }));
        assert_eq!(full.source, "conv-1");
        assert_eq!(full.date_ms, 1_700_000_000_000);
        assert_eq!(full.thumbnail_label, "image");
        assert_eq!(full.media_id, "m1");
        assert_eq!(full.source_msg_id, "msg-1");

        let kind_source = map_favorite_record(&json!({
            "source_kind": "chat",
            "created_at": 1_600_000_000_000_i64,
            "kind": ""
        }));
        assert_eq!(kind_source.source, "chat");
        assert_eq!(kind_source.date_ms, 1_600_000_000_000);
        assert_eq!(kind_source.thumbnail_label, "收藏");

        let no_dates = map_favorite_record(&json!({"source_conv": "c"}));
        assert_eq!(no_dates.date_ms, 0);
    }

    #[test]
    fn list_maps_items_array_and_tolerates_missing() {
        let wrapped = map_favorite_items(&json!({
            "items": [
                {"id": "1", "text": "a"},
                {"id": "2", "kind": "video"}
            ]
        }));
        assert_eq!(wrapped.len(), 2);
        assert_eq!(wrapped[0].title, "a");
        assert_eq!(wrapped[1].title, "video");

        assert!(map_favorite_items(&json!({})).is_empty());
        assert!(map_favorite_items(&json!({"items": "not-array"})).is_empty());
        assert_eq!(
            map_favorite_items(&json!({"items": [null, "x", {"id": "3"}]})).len(),
            1
        );
    }
}
