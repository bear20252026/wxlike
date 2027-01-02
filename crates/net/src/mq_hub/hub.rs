//! Hub 装配根：`MqHub` 生命周期、`run_mq_hub*` 入口与泄漏善后句柄。

use std::sync::Arc;

use anyhow::Context as _;
use tokio::task::JoinHandle;
use wxlike_mq::MqRouter;

use super::model::MqHubOptions;
use super::routing::spawn_route_renewal;
use super::state::{build_hub_state, HubHandle};
use super::tasks::{
    spawn_accept_loop, spawn_consume_loop, spawn_delivery_prune, spawn_reclaim_patrol,
};

pub struct MqHub {
    pub hub_id: String,
    pub endpoint: quinn::Endpoint,
    handle: HubHandle,
    tasks: Vec<JoinHandle<()>>,
}
impl MqHub {
    pub fn local_addr(&self) -> anyhow::Result<std::net::SocketAddr> {
        Ok(self.endpoint.local_addr()?)
    }

    /// Server-side injection point: lets the platform service push system
    /// envelopes (friend/group events) through the same routing as client
    /// traffic, without holding a QUIC connection itself.
    pub fn handle(&self) -> HubHandle {
        self.handle.clone()
    }
}
/// 丢弃句柄 = 停止（中止任务 + 关 endpoint），但**不注销路由表**——
/// Drop 无法 await。模拟崩溃（ops_recovery 靠它释放端口重绑）、短命测试
/// 进程都依赖这个语义；要注销必须走 [`MqHub::shutdown`]。
impl Drop for MqHub {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
        self.endpoint.close(0u32.into(), b"hub shutdown");
    }
}
impl MqHub {
    /// 完整优雅停机：路由表注销（多节点下其他 hub 立刻停止向它投递）→
    /// 停止接受新连接并通知现有连接泵退出 → 在 `grace` 内等待连接任务完成
    /// 注销 → 中止并回收 hub 后台任务（消费/续租/清理循环）。不再泄漏
    /// `MqHub`，也不再依赖 `mem::forget` 常驻到进程退出。
    pub async fn shutdown(self) {
        self.shutdown_with_grace(std::time::Duration::from_secs(5))
            .await;
    }

    /// 带停机宽限期的 [`Self::shutdown`]；server 组合根把剩余停机预算传进来。
    pub async fn shutdown_with_grace(mut self, grace: std::time::Duration) {
        let started = std::time::Instant::now();
        if let Err(err) = self
            .handle
            .state
            .router
            .routes
            .unregister_hub(&self.hub_id)
            .await
        {
            tracing::warn!(hub = %self.hub_id, error = %err, "unregister_hub on shutdown failed");
        }
        // 先阻断新连接/新任务，再关 endpoint 唤醒停在读上的 QUIC 连接；
        // 已认证连接的入站泵在 select 里看到取消令牌后走正常释放路径。
        self.handle.state.shutdown.cancel();
        // 先关任务跟踪器：TaskTracker::wait 只有在 close 之后才会返回，
        // 否则即使 0 条连接也会一直等到超时。
        self.handle.state.conn_tasks.close();
        self.endpoint.close(0u32.into(), b"hub shutdown");
        if tokio::time::timeout(grace, self.handle.state.conn_tasks.wait())
            .await
            .is_err()
        {
            tracing::warn!(
                hub = %self.hub_id,
                grace_ms = grace.as_millis() as u64,
                "hub 连接未在宽限期内全部退出，继续回收后台任务"
            );
        }
        for task in &self.tasks {
            task.abort();
        }
        let remaining = grace
            .saturating_sub(started.elapsed())
            .max(std::time::Duration::from_millis(1));
        let _ = tokio::time::timeout(remaining, async {
            for task in self.tasks.drain(..) {
                let _ = task.await;
            }
        })
        .await;
    }
}
/// Bind a QUIC hub that routes via `router` (memory or redis backend).
/// 便捷入口：**用 `StaticAuth`（token 原样当 `user_id`，不校验凭据）**。
///
/// 这是给测试与本地开发用的——它不查 session 表，任何非空字符串都能进来。
/// 生产必须用 [`run_mq_hub_with`] 注入真认证器（见 `crate::auth`）。
/// 为了不让它被误用，每次调用都会打一条 `warn` 日志。
pub async fn run_mq_hub(
    hub_id: impl Into<String>,
    addr: std::net::SocketAddr,
    router: MqRouter,
) -> anyhow::Result<MqHub> {
    let hub_id = hub_id.into();
    tracing::warn!(
        hub = %hub_id,
        "run_mq_hub 使用 StaticAuth（不校验凭据），仅用于测试与本地开发；         生产请用 run_mq_hub_with 注入基于 session 表的认证器"
    );
    run_mq_hub_with(
        hub_id,
        addr,
        router,
        MqHubOptions {
            auth: Some(Arc::new(crate::auth::StaticAuth)),
            ..Default::default()
        },
    )
    .await
}
/// Same, with explicit options (offline store, message store, dedup cap).
pub async fn run_mq_hub_with(
    hub_id: impl Into<String>,
    addr: std::net::SocketAddr,
    router: MqRouter,
    options: MqHubOptions,
) -> anyhow::Result<MqHub> {
    let hub_id = hub_id.into();
    let endpoint = match options.cert_dir.as_deref() {
        Some(dir) => crate::transport::make_server_endpoint_persistent(addr, dir)?,
        None => crate::transport::make_server_endpoint(addr)?,
    };

    router
        .routes
        .register_hub(&hub_id)
        .await
        .context("register hub")?;

    let state = build_hub_state(hub_id.clone(), router, options);

    let mut tasks = vec![
        spawn_accept_loop(endpoint.clone(), state.clone()),
        spawn_consume_loop(state.clone()),
    ];
    if let Some(task) = spawn_route_renewal(state.clone()) {
        tasks.push(task);
    }
    if let Some(task) = spawn_delivery_prune(state.clone()) {
        tasks.push(task);
    }
    if let Some(task) = spawn_reclaim_patrol(state.clone()) {
        tasks.push(task);
    }

    Ok(MqHub {
        hub_id,
        endpoint,
        handle: HubHandle { state },
        tasks,
    })
}
