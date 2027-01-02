//! hub 归档控制帧的双后端分派（#684 Stage 3B-3a 写侧闭环）。
//!
//! 把 session 控制帧里依赖归档的读取/裁决收敛到一处：PG 模式走
//! [`ArchiveWritePort`]（M037 `history_archive_*` 表，多实例共享），SQLite 模式
//! 回退 legacy [`wxlike_core::Store`] 同步路径（既有行为零回归）。
//!
//! 这里只覆盖归档正文链路（回执归属读取、撤回作者裁决）；delivery_outbox 由
//! `state.delivery_outbox`（PG 模式）或 `state.storage`（SQLite 模式）承担。

use std::sync::Arc;

use wxlike_core::Envelope;

use super::state::HubState;
use super::store_offload::offload_store;

/// 回执归属校验所需的原消息信封。
///
/// * `Ok(Some(env))`：找到原消息，调用方继续 conv / 作者 / 收件人校验；
/// * `Ok(None)`：无归档后端或 `msg_id` 未知——调用方静默丢弃该回执；
/// * `Err(err)`：归档查询失败；本函数已撤回 seen 占位以便客户端重试，调用方直接上抛。
pub(super) async fn receipt_original_env(
    state: &Arc<HubState>,
    env: &Envelope,
    target: [u8; 16],
) -> anyhow::Result<Option<Envelope>> {
    if let Some(writer) = &state.archive_writer {
        match writer.archive_message_by_id(&target).await {
            Ok(Some(original)) => Ok(Some(original)),
            Ok(None) => {
                eprintln!("[mq-hub] receipt for an unknown message, dropping");
                Ok(None)
            }
            Err(err) => {
                // 存储查询失败：撤回 seen 占位，允许客户端重试，避免重试黑洞。
                state.seen.lock().await.remove(env.msg_id);
                Err(err)
            }
        }
    } else {
        let Some(store) = &state.storage else {
            eprintln!("[mq-hub] receipt without archival storage, dropping");
            return Ok(None);
        };
        let store = store.clone();
        match offload_store(store, move |store| store.message_by_id(&target)).await {
            Ok(Some(original)) => Ok(Some(original.envelope)),
            Ok(None) => {
                eprintln!("[mq-hub] receipt for an unknown message, dropping");
                Ok(None)
            }
            Err(err) => {
                state.seen.lock().await.remove(env.msg_id);
                Err(err)
            }
        }
    }
}

/// 撤回作者裁决：PG 走归档写端口（作者绑定 WHERE），SQLite 走 legacy Store。
///
/// 没有权威存储（或缺少 `refers_to`）时 fail-closed 返回 `false`，不转发撤回
/// （历史上这里曾放行，等于让任意成员撤回别人的消息，M-03）。查询失败时本函数
/// 已撤回 seen 占位以便客户端重试，调用方直接上抛。
pub(super) async fn recall_permitted(
    state: &Arc<HubState>,
    env: &Envelope,
    target: Option<[u8; 16]>,
) -> anyhow::Result<bool> {
    if let Some(writer) = &state.archive_writer {
        let Some(target) = target else {
            return Ok(false);
        };
        match writer
            .withdraw_archive(&target, &env.conv_id, &env.sender)
            .await
        {
            Ok(permitted) => Ok(permitted),
            Err(err) => {
                state.seen.lock().await.remove(env.msg_id);
                Err(err)
            }
        }
    } else {
        let (Some(store), Some(target)) = (&state.storage, target) else {
            // 无权威存储或无目标 id：无法确认 frame 是 sender 自己写的，fail closed。
            return Ok(false);
        };
        let store = store.clone();
        let conv_id = env.conv_id.clone();
        let sender = env.sender.clone();
        match offload_store(store, move |store| {
            store.withdraw(&target, &conv_id, &sender)
        })
        .await
        {
            Ok(permitted) => Ok(permitted),
            Err(err) => {
                state.seen.lock().await.remove(env.msg_id);
                Err(err)
            }
        }
    }
}
