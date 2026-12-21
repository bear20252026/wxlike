//! 列表端点共用的分页默认值。
//!
//! 旧的 G05 列表 helper（游标解析/LIKE 转义/统一响应尾）已随旧 HTTP 路由删除；
//! 这里只保留仍在使用的默认页大小。

/// 未显式给 limit 时的默认页大小。
pub(crate) const DEFAULT_PAGE: i64 = 20;
