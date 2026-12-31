//! 动态（状态）生命周期清理（StatusOps）。

use crate::error::Result;
use crate::Platform;

/// 动态（状态）生命周期切片：清理过期状态，返回清理条数。
#[async_trait::async_trait]
pub trait StatusOps {
    async fn sweep_expired_statuses(&self) -> Result<usize>;
}

#[async_trait::async_trait]
impl StatusOps for Platform {
    async fn sweep_expired_statuses(&self) -> Result<usize> {
        Platform::sweep_expired_statuses(self).await
    }
}
