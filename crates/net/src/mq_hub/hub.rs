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
/// 进程都依赖这个语义；要注销必须走 [`MqHub::shutdown`] 或 `leak` 的
/// [`HubLease`]。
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
    /// 中止任务 → 关 endpoint。`Drop` 只能做后两步（无法 await），
    /// 所以注销必须走这里或 [`MqHub::leak`] 的钩子。
    pub async fn shutdown(self) {
        if let Err(err) = self
            .handle
            .state
            .router
            .routes
            .unregister_hub(&self.hub_id)
            .await
        {
            eprintln!("[mq-hub] unregister_hub on shutdown failed: {err:#}");
        }
        for t in &self.tasks {
            t.abort();
        }
        self.endpoint.close(0u32.into(), b"hub shutdown");
    }

    /// M-11（第四轮审计 #32 补批）：常驻到进程退出（server 原先裸调
    /// `mem::forget` 语义的显式化）。返回的 [`HubLease`] 是泄漏之后唯一
    /// 能做的善后——路由表注销：优雅停机时让多节点拓扑立刻忘记本 hub，
    /// 而不是把死地址留到租约过期。
    pub fn leak(self) -> HubLease {
        let lease = HubLease {
            routes: self.handle.state.router.routes.clone(),
            hub_id: self.hub_id.clone(),
        };
        std::mem::forget(self);
        lease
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
/// [`MqHub::leak`] 的停机钩子：泄漏后 hub 本体不可达，唯一善后是路由表
/// 注销。进程意外崩溃时没有它，残留条目由 MQ 后端的租约回收兜底。
pub struct HubLease {
    routes: std::sync::Arc<dyn wxlike_mq::RouteTable>,
    hub_id: String,
}
impl HubLease {
    /// 从路由表注销本 hub（幂等；失败不 panic，由调用方记日志）。
    pub async fn unregister(&self) -> anyhow::Result<()> {
        self.routes.unregister_hub(&self.hub_id).await
    }
}
