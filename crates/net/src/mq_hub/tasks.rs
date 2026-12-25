//! 后台任务循环：accept、MQ 消费、回收巡逻、投递清理。

use std::sync::Arc;

use tokio::task::JoinHandle;
use wxlike_mq::hub_queue;

use super::model::DELIVERY_RETENTION_MS;
use super::routing::deliver_bytes;
use super::session::serve_conn;
use super::state::{HubState, PreauthPermit};
use super::store_offload::offload_store;

/// QUIC accept loop：每个进来的连接单独起一个 `serve_conn` 任务。
pub(super) fn spawn_accept_loop(endpoint: quinn::Endpoint, state: Arc<HubState>) -> JoinHandle<()> {
    tokio::spawn(accept_loop(endpoint, state))
}
async fn accept_loop(endpoint: quinn::Endpoint, state: Arc<HubState>) {
    loop {
        let incoming = tokio::select! {
            biased;
            _ = state.shutdown.cancelled() => break,
            incoming = endpoint.accept() => incoming,
        };
        let Some(incoming) = incoming else { break };
        let Ok(conn) = incoming.await else { continue };
        // 预鉴权预算必须在 accept_bi()/起握手任务**之前**获取：否则空连接可以
        // 先占住控制流、再慢慢发 Hello，绕过全局/每 IP 的未认证连接上限。
        let ip = conn.remote_address().ip();
        let permit = match state.preauth.try_acquire(Some(ip)) {
            Ok(permit) => Some(permit),
            Err(limit) => {
                state.metrics.limit_dropped(limit);
                // 还没有控制流，无法发 HelloReject；直接关闭 QUIC 连接。
                conn.close(0u32.into(), b"too many unauthenticated connections");
                continue;
            }
        };
        spawn_conn_task(conn, state.clone(), permit);
    }
}
/// 一条连接一个任务；连接级错误只记一行。任务交给 `conn_tasks` 追踪，
/// 优雅停机时可按宽限期等待连接泵退出并完成注销。
fn spawn_conn_task(conn: quinn::Connection, state: Arc<HubState>, permit: Option<PreauthPermit>) {
    let tasks = state.conn_tasks.clone();
    tasks.spawn(async move {
        if let Err(err) = serve_conn(conn, state, permit).await {
            eprintln!("[mq-hub] conn error: {err:#}");
        }
    });
}
/// queue consume loop：消费其他 hub 路由到本 hub 的帧。
pub(super) fn spawn_consume_loop(state: Arc<HubState>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let queue = hub_queue(&state.hub_id);
        match state.router.reliable.clone() {
            Some(rq) => consume_reliable(state, rq, queue).await,
            None => consume_memory(state, queue).await,
        }
    })
}
/// at-least-once 后端：**投递成功才 ack**（issue #9），失败留给 patrol 重领。
async fn consume_reliable(
    state: Arc<HubState>,
    rq: Arc<dyn wxlike_mq::ReliableQueue>,
    queue: String,
) {
    loop {
        match rq.consume_entry(&queue).await {
            Ok((id, bytes)) => deliver_and_ack(&state, &rq, &queue, id, bytes).await,
            Err(err) => {
                eprintln!("[mq-hub] stream consume error: {err:#}");
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
        }
    }
}
async fn deliver_and_ack(
    state: &Arc<HubState>,
    rq: &Arc<dyn wxlike_mq::ReliableQueue>,
    queue: &str,
    id: String,
    bytes: Vec<u8>,
) {
    match deliver_bytes(state, &bytes).await {
        Ok(()) => {
            if let Err(err) = rq.ack(queue, &id).await {
                eprintln!("[mq-hub] ack {id} failed: {err:#}");
            }
        }
        Err(err) => {
            eprintln!("[mq-hub] deliver {id} failed, leaving it for reclaim: {err:#}");
            // 不 ack：等 lease 到期由 patrol 重新领走
        }
    }
}
/// 无 ack 能力的 memory 后端（仅测试/单机）：投递失败只能留日志。
async fn consume_memory(state: Arc<HubState>, queue: String) {
    loop {
        if let Err(err) = consume_memory_once(&state, &queue).await {
            eprintln!("[mq-hub] consume error: {err:#}");
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    }
}
/// 消费一条并投递；投递失败只记日志（无 ack 后端没有重投通道）。
async fn consume_memory_once(state: &Arc<HubState>, queue: &str) -> anyhow::Result<()> {
    let bytes = state.router.mq.consume(queue).await?;
    if let Err(err) = deliver_bytes(state, &bytes).await {
        eprintln!("[mq-hub] deliver failed (no-ack backend): {err:#}");
    }
    Ok(())
}
/// patrol: reclaim entries a dead consumer never acknowledged.
pub(super) fn spawn_reclaim_patrol(state: Arc<HubState>) -> Option<JoinHandle<()>> {
    let (rq, idle_ms) = (state.router.reliable.clone()?, state.reclaim_idle_ms?);
    let queue = hub_queue(&state.hub_id);
    let period = std::time::Duration::from_millis((idle_ms / 2).max(100));
    Some(tokio::spawn(async move {
        loop {
            tokio::time::sleep(period).await;
            if let Err(err) = reclaim_stale(&state, &rq, &queue, idle_ms).await {
                eprintln!("[mq-hub] reclaim failed: {err:#}");
            }
        }
    }))
}
async fn reclaim_stale(
    state: &Arc<HubState>,
    rq: &Arc<dyn wxlike_mq::ReliableQueue>,
    queue: &str,
    idle_ms: u64,
) -> anyhow::Result<()> {
    for (id, bytes) in rq.claim_stale(queue, idle_ms).await? {
        if deliver_bytes(state, &bytes).await.is_ok() {
            if let Err(err) = rq.ack(queue, &id).await {
                eprintln!("[mq-hub] ack reclaimed {id} failed: {err:#}");
            }
        }
    }
    Ok(())
}
/// 投递任务的清理（issue #11）：任务行只在"这条消息可能还要补投"时有意义。
/// 留一周足够覆盖客户端重试窗口，再老的删掉——否则表只增不减。
pub(super) fn spawn_delivery_prune(state: Arc<HubState>) -> Option<JoinHandle<()>> {
    if state.delivery_outbox.is_none() && state.storage.is_none() {
        return None;
    }
    Some(tokio::spawn(prune_deliveries_loop(state)))
}
async fn prune_deliveries_loop(state: Arc<HubState>) {
    let period = DELIVERY_RETENTION_MS / 4;
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(period as u64)).await;
        let outcome: anyhow::Result<usize> = if let Some(outbox) = &state.delivery_outbox {
            outbox.prune_deliveries(DELIVERY_RETENTION_MS).await
        } else if let Some(store) = &state.storage {
            offload_store(store.clone(), |store| {
                store.prune_deliveries(DELIVERY_RETENTION_MS)
            })
            .await
        } else {
            return;
        };
        match outcome {
            Ok(0) => {}
            Ok(n) => tracing::debug!(rows = n, "pruned delivery outbox"),
            Err(err) => eprintln!("[mq-hub] prune delivery outbox failed: {err:#}"),
        }
    }
}
