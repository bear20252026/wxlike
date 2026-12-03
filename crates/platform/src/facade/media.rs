//! 媒体转码引用查询（MediaOps）。

use crate::error::Result;
use crate::Platform;

/// Media 门面的转码引用切片：客户端发视频前查"这一档能不能播"。
pub trait MediaOps {
    fn video_ref(&self, video_id: &str) -> Result<Option<crate::VideoRefView>>;
}

impl MediaOps for Platform {
    fn video_ref(&self, video_id: &str) -> Result<Option<crate::VideoRefView>> {
        Platform::video_ref(self, video_id)
    }
}
