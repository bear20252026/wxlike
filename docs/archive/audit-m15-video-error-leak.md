# M-15：Video 500 泄露完整 anyhow 链

审计基线 `60895e18`；对应 `AUDIT-60895e18.md` 的 M-15（Medium）。

## 根因

`docs/api.md` 的契约是：错误体只有 `{"error": "<面向客户端的一句话>"}`，
SQL/IO 细节只进服务端日志。但 video 的若干 500 分支直接把任何错误链拼进响应：

```rust
.map_err(|e| ApiError::internal(format!("{e:#}")))?;
```

`{e:#}` 是 anyhow 的"单行完整链"，会把 `context` 一层层带上——里面可能有
`open video db /srv/wxlike/video.db`、`ffmpeg exited with status ...`、
SQL 片段。攻击者拿不到数据，但能拿到**部署布局与内部实现**，这是审计要消掉的
信息面。

## 修复

`crates/video/src/lib.rs` 新增唯一出口：

```rust
pub(crate) const VIDEO_INTERNAL_ERROR: &str = "video service internal error";

pub(crate) fn internal_error(err: &anyhow::Error, what: &str) -> ApiError {
    tracing::error!(error = %format!("{err:#}"), "{what}");
    ApiError::internal(VIDEO_INTERNAL_ERROR)
}
```

- 完整链进 `tracing::error!`（带固定 `what`，日志里能定位是哪个动作）；
- 响应体只有固定一句，客户端行为稳定，也不随平台（Unix/Windows 错误文本）漂移。

替换的调用点：

| 位置 | 动作 |
| --- | --- |
| `lib.rs` 上传配额检查的 `None` 分支 | `internal_error(&err, "video quota check failed")` |
| `lib.rs` `ingest_file` | `video ingest failed` |
| `lib.rs` `set_owner` | `video owner write failed` |
| `lib.rs` `serve_file` 的 `spawn_blocking` join | 复用 `panic_as_internal`（固定 `video storage failure`） |
| `live.rs` 窗口读取 / 清单读取 / 推片落盘 / 停播 | `internal_error(..., "live ... failed")` |
| `live.rs` 两处 `spawn_blocking` join | 复用 `panic_as_internal` |
| `stats.rs` `/stats`、`/stats/viewers` 查询 | `internal_error(..., "watch ... query failed")` |

`panic_as_internal` 本来就已经是固定文案（`video storage failure`），这次只是把
剩下绕开它的 join 错误也收进去。

## 测试

`crates/video/tests/error_contract.rs::internal_errors_do_not_leak_storage_details`：

1. 造一个坏库：把 `{root}/video.db` 写成 `"this is not a sqlite database"`；
2. `GET /api/video/{id}/stats` 必然走 500；
3. 断言 `error` 逐字等于 `video service internal error`；
4. 断言响应体不含 `video.db`、`sqlite`、临时目录绝对路径。

这条用一个**真实会失败的存储**触发 500，而不是单测里手搓错误，能同时证明
handler 的 `map_err` 链没有绕开统一出口。

## 残余风险

- 4xx 的错误文案仍会回显**调用方自己给的输入**（如非法 `stream_key`、字段名），
  这是契约要求的"告诉调用方哪一项错了"，不是内部信息。
- 日志里保留完整链是刻意的：排障需要路径/命令/状态码；访问日志与错误日志的
  权限边界由部署侧负责，不在本条的代码范围。
