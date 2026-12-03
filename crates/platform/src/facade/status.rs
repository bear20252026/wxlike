//! 动态（状态）生命周期清理（StatusOps）。

use crate::error::Result;
use crate::Platform;

/// 动态（状态）生命周期切片：清理过期状态，返回清理条数。
pub trait StatusOps {
    fn sweep_expired_statuses(&self) -> Result<usize>;
}

impl StatusOps for Platform {
    fn sweep_expired_statuses(&self) -> Result<usize> {
        Platform::sweep_expired_statuses(self)
    }
}
