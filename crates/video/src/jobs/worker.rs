//! 后台 worker：按轮询间隔驱动 [`VideoStore::run_worker_round`]。

use super::*;

/// 起一个作业 worker（每 `poll` 一轮，直到进程退出）。
pub fn spawn_worker(store: VideoStore, poll: Duration) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(poll);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            worker_round(&store).await;
        }
    })
}

async fn worker_round(store: &VideoStore) {
    match store.run_worker_round().await {
        Ok(report) if report == WorkerReport::default() => {}
        Ok(report) => tracing::info!(?report, "video worker 一轮"),
        Err(err) => tracing::error!(error = %err, "video worker 轮次失败"),
    }
}
