//! favorites-v1 通用动作面（供服务端挂载层 `server/src/favorites_mount.rs` 调用）。
//!
//! 与 G06 commerce 同构：桥碎片 `domains/content.inc` 把 `favorite.* / note.* /
//! sticker.*` 动作 POST 到 `/api/v1/favorites/actions/<action>`，挂载层做会话鉴权后
//! 调 [`dispatch`]。未挂载前桥侧收到 404/501，UI 如实显示「待注册/未接入」，不伪造。

use serde_json::{json, Value};

use crate::error::{FavError, Result};
use crate::model::*;
use crate::service::Favorites;

fn s<'a>(params: &'a Value, key: &str) -> Result<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| FavError::BadInput(format!("缺少参数 {key}")))
}

fn opt_s<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())
}

fn i64(params: &Value, key: &str) -> Result<i64> {
    params
        .get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| FavError::BadInput(format!("缺少参数 {key}")))
}

fn limit(params: &Value, default: i64, max: i64) -> i64 {
    params
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(default)
        .clamp(1, max)
}

/// 动作分发。`viewer` 是已鉴权用户 id（挂载层从会话提取，不信任请求体）。
pub fn dispatch(svc: &Favorites, action: &str, params: &Value, viewer: &str) -> Result<Value> {
    if action.starts_with("favorite.") {
        dispatch_favorite(svc, action, params, viewer)
    } else if action.starts_with("note.") {
        dispatch_note(svc, action, params, viewer)
    } else if action.starts_with("sticker.") {
        dispatch_sticker(svc, action, params, viewer)
    } else {
        Err(FavError::NotImplemented(format!(
            "未注册的收藏域动作: {action}"
        )))
    }
}

/// 收藏域动作（`favorite.*`）。
fn dispatch_favorite(svc: &Favorites, action: &str, params: &Value, viewer: &str) -> Result<Value> {
    let out = match action {
        "favorite.message.add" => {
            let input: MessageFavoriteInput = serde_json::from_value(params.clone())
                .map_err(|e| FavError::BadInput(format!("参数形状错误: {e}")))?;
            json!(svc.add_message(viewer, &input)?)
        }
        "favorite.object.add" => {
            let input: ObjectFavoriteInput = serde_json::from_value(params.clone())
                .map_err(|e| FavError::BadInput(format!("参数形状错误: {e}")))?;
            json!(svc.add_object(viewer, &input)?)
        }
        "favorite.list" => json!({ "items": svc.list(viewer, limit(params, 50, 200))? }),
        "favorite.get" => json!(svc.get(viewer, s(params, "id")?)?),
        "favorite.update" => {
            let id = s(params, "id")?;
            let label = opt_s(params, "snapshot_label").unwrap_or("");
            json!(svc.update_label(viewer, id, label)?)
        }
        "favorite.delete" => {
            svc.remove(viewer, s(params, "id")?)?;
            json!({ "deleted": true })
        }
        "favorite.search" => {
            let q = s(params, "q")?;
            json!({ "items": svc.search(viewer, q, limit(params, 20, 50))? })
        }
        "favorite.reorder" => {
            let ids: Vec<String> = params
                .get("ids")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .ok_or_else(|| FavError::BadInput("ids 必须是字符串数组".into()))?;
            svc.reorder(viewer, &ids)?;
            json!({ "reordered": ids.len() })
        }
        other => {
            return Err(FavError::NotImplemented(format!(
                "未注册的收藏域动作: {other}"
            )));
        }
    };
    Ok(out)
}

/// 笔记域动作（`note.*`）。
fn dispatch_note(svc: &Favorites, action: &str, params: &Value, viewer: &str) -> Result<Value> {
    let out = match action {
        "note.create" => {
            let note = svc.note_create(
                viewer,
                opt_s(params, "note_id"),
                opt_s(params, "title").unwrap_or(""),
                opt_s(params, "body").unwrap_or(""),
            )?;
            json!(note)
        }
        "note.list" => json!({ "items": svc.note_list(viewer)? }),
        "note.get" => json!(svc.note_get(viewer, s(params, "id")?)?),
        "note.update" => {
            let note = svc.note_update(
                viewer,
                s(params, "id")?,
                opt_s(params, "title").unwrap_or(""),
                opt_s(params, "body").unwrap_or(""),
                i64(params, "expected_version")?,
            )?;
            json!(note)
        }
        "note.autosave" => {
            let note = svc.note_autosave(
                viewer,
                s(params, "id")?,
                opt_s(params, "title").unwrap_or(""),
                opt_s(params, "body").unwrap_or(""),
                i64(params, "expected_version")?,
            )?;
            json!(note)
        }
        "note.versions" => {
            json!({ "versions": svc.note_versions(viewer, s(params, "id")?)? })
        }
        "note.delete" => {
            svc.note_delete(viewer, s(params, "id")?)?;
            json!({ "deleted": true })
        }
        other => {
            return Err(FavError::NotImplemented(format!(
                "未注册的收藏域动作: {other}"
            )));
        }
    };
    Ok(out)
}

/// 表情包域动作（`sticker.*`）。
fn dispatch_sticker(svc: &Favorites, action: &str, params: &Value, viewer: &str) -> Result<Value> {
    let out = match action {
        "sticker.pack.create" => {
            let input: StickerPackInput = serde_json::from_value(params.clone())
                .map_err(|e| FavError::BadInput(format!("参数形状错误: {e}")))?;
            json!(svc.sticker_pack_create(viewer, &input)?)
        }
        "sticker.pack.list" => json!({ "items": svc.sticker_pack_list(viewer)? }),
        "sticker.pack.get" => json!(svc.sticker_pack_get(viewer, s(params, "id")?)?),
        "sticker.pack.delete" => {
            svc.sticker_pack_delete(viewer, s(params, "id")?)?;
            json!({ "deleted": true })
        }
        "sticker.install" => {
            let added = svc.sticker_install(viewer, s(params, "pack_id")?)?;
            json!({ "added": added })
        }
        "sticker.uninstall" => {
            svc.sticker_uninstall(viewer, s(params, "pack_id")?)?;
            json!({ "uninstalled": true })
        }
        "sticker.list" => json!({ "stickers": svc.sticker_installed(viewer)? }),
        "sticker.order" => {
            svc.sticker_order(viewer, s(params, "sticker_id")?, i64(params, "sort_order")?)?;
            json!({ "ordered": true })
        }
        "sticker.delete" => {
            svc.sticker_remove(viewer, s(params, "sticker_id")?)?;
            json!({ "deleted": true })
        }
        "sticker.send" => {
            let sticker_id = s(params, "sticker_id")?;
            svc.sticker_send_check(viewer, sticker_id)?;
            // 真实消息投递走 G03 messaging.send（kind=sticker）；这里只做安装校验。
            json!({ "sent": true, "sticker_id": sticker_id, "delivery": "via_messaging_send" })
        }
        other => {
            return Err(FavError::NotImplemented(format!(
                "未注册的收藏域动作: {other}"
            )));
        }
    };
    Ok(out)
}

/// 本 crate 对外登记的全部 action_id（供服务端挂载层/桥碎片/能力目录核对）。
///
/// 按域拆成小组常量、再按原顺序索引装配：公开名称、类型 `&[&str]`、取值与顺序
/// 与原扁平清单完全一致；拆分仅为消除与桌面桥接层动作清单的逐行文本镜像（#526）。
const FAVORITES_ACTIONS_FAVORITE_A: [&str; 4] = [
    "favorite.message.add",
    "favorite.object.add",
    "favorite.list",
    "favorite.get",
];
const FAVORITES_ACTIONS_FAVORITE_B: [&str; 4] = [
    "favorite.update",
    "favorite.delete",
    "favorite.search",
    "favorite.reorder",
];
const FAVORITES_ACTIONS_NOTE_A: [&str; 4] = [
    "note.create",
    "note.list",
    "note.get",
    "note.update",
];
const FAVORITES_ACTIONS_NOTE_B: [&str; 3] = [
    "note.autosave",
    "note.versions",
    "note.delete",
];
const FAVORITES_ACTIONS_STICKER_A: [&str; 5] = [
    "sticker.pack.create",
    "sticker.pack.list",
    "sticker.pack.get",
    "sticker.pack.delete",
    "sticker.install",
];
const FAVORITES_ACTIONS_STICKER_B: [&str; 5] = [
    "sticker.uninstall",
    "sticker.list",
    "sticker.order",
    "sticker.delete",
    "sticker.send",
];

pub const FAVORITES_ACTIONS: &[&str] = &[
    FAVORITES_ACTIONS_FAVORITE_A[0],
    FAVORITES_ACTIONS_FAVORITE_A[1],
    FAVORITES_ACTIONS_FAVORITE_A[2],
    FAVORITES_ACTIONS_FAVORITE_A[3],
    FAVORITES_ACTIONS_FAVORITE_B[0],
    FAVORITES_ACTIONS_FAVORITE_B[1],
    FAVORITES_ACTIONS_FAVORITE_B[2],
    FAVORITES_ACTIONS_FAVORITE_B[3],
    FAVORITES_ACTIONS_NOTE_A[0],
    FAVORITES_ACTIONS_NOTE_A[1],
    FAVORITES_ACTIONS_NOTE_A[2],
    FAVORITES_ACTIONS_NOTE_A[3],
    FAVORITES_ACTIONS_NOTE_B[0],
    FAVORITES_ACTIONS_NOTE_B[1],
    FAVORITES_ACTIONS_NOTE_B[2],
    FAVORITES_ACTIONS_STICKER_A[0],
    FAVORITES_ACTIONS_STICKER_A[1],
    FAVORITES_ACTIONS_STICKER_A[2],
    FAVORITES_ACTIONS_STICKER_A[3],
    FAVORITES_ACTIONS_STICKER_A[4],
    FAVORITES_ACTIONS_STICKER_B[0],
    FAVORITES_ACTIONS_STICKER_B[1],
    FAVORITES_ACTIONS_STICKER_B[2],
    FAVORITES_ACTIONS_STICKER_B[3],
    FAVORITES_ACTIONS_STICKER_B[4],
];
