# M-12 / M-13：FFmpeg 管道死锁与匿名观看上报无界

审计基线 `60895e18`；对应 `AUDIT-60895e18.md` 的 M-12、M-13（Medium）。
两条都是"资源面没有上限"，但机理不同：M-12 是子进程管道互等，M-13 是匿名端点
可以无限写库。

## M-12：waveform FFmpeg stdout deadlock

### 根因

`FfmpegRunner::wait_with_deadline` 给子进程接了 `Stdio::piped()`，然后循环
`try_wait` 等退出，退出后才 `wait_with_output` 去读管道。管道缓冲只有 64KB：
FFmpeg 写满之后阻塞在 `write`，而父进程在等它退出——两边互等到 deadline，
再被 `kill`，波形作业必然失败。

`render_waveform` 正是往 stdout 写 PCM：8kHz / 16bit / 单声道 = **16KB/s**，
4 秒就填满管道；一小时的音频是 57MB。这不是"极端输入"，是正常长音频。

### 修复

1. **边等边读**（`processing.rs::wait_with_deadline`）。`spawn` 之后立刻把
   `stdout`/`stderr` 取出来，各起一个读取线程，再进 `try_wait` 循环。超时/取消
   时先 `kill` + `wait` 收尸，再 join 两个线程——不能把线程漏在后台。
2. **读取有上限但不停止读取**（`read_capped`）。单侧最多留
   `PIPE_CAP_BYTES = 32MiB`，超过的部分读进 `sink` 丢掉：停止读取只会把子进程
   重新堵死，正是要修的东西。被截断时向上返回 `BudgetExceeded`，不拿半截数据
   当成功。
3. **PCM 落文件**（`render_waveform`）。不再用 `-f s16le -` 写 stdout，而是写
   `waveform.pcm`；读之前先 `metadata().len()` 对预算，超过直接拒绝，连读都不读。
   `read_pcm` 无论成败都删临时文件。同时给 FFmpeg 加 `-t <max_duration_ms>`，
   让解码长度本身也受预算约束。
4. 删除已无用的 `finish_process`（原实现里"退出后才读"的那一半）。

### 测试

- `read_capped_keeps_the_prefix_but_drains_the_rest`：超限只留前缀、`cut=true`，
  且底层 reader 被读到 EOF；未超限原样返回。
- `large_child_output_does_not_deadlock_the_waiter`（`#[cfg(unix)]`，用 `sh`
  造大输出）：子进程向两个管道各写 300KB（远超 64KB），旧实现会挂死，
  新实现必须返回完整 300KB。Windows 上这条不跑；管道读线程本身是跨平台的。
- `long_audio_waveform_finishes_without_pipe_backpressure`（`#[ignore]`，需要
  ffmpeg）：生成 10 分钟 8kHz 单声道音频（PCM 9.6MB），断言波形 JSON 的
  `duration_ms >= 590000`、`bars == 40`、`waveform.pcm` 已清理。
  本机实跑：`1 passed ... finished in 0.78s`（旧实现会卡到 10 分钟 deadline）。

## M-13：匿名 watch events 无界

### 根因

`POST /api/video/{id}/view` 挂在公开路由上（播放面不能要求 `Authorization`），
`record_watch` 只校验字段形状：

- 没有幂等键：客户端超时重发同一条心跳，库里就多一行，`total_watched_ms` 翻倍；
- 没有限流：脚本可以用一个 `viewer` 字符串无限 POST；
- 没有容量上限：单视频事件表可以无限长；
- 没有保留期：明细永久保留，即使聚合只关心最近行为。

### 修复

1. **幂等键**（`WatchEvent.event_id`，可选，≤64 字符、不含控制字符）。
   `watch_events` 新增可空列 `event_id`，并建部分唯一索引
   `(video_id, viewer, event_id) WHERE event_id IS NOT NULL AND event_id <> ''`。
   命中已有行时原样回执**原来那条**（同一个 `event_id`），不消耗限流令牌；
   并发撞唯一索引时在同一连接里取回已有 id，不报 500。
   老库用 `ensure_column` 补列（幂等），老客户端不传 `event_id` 时行为与之前一致。
2. **两道令牌桶**（`WatchLimiter`，进程内存）。按 `viewer`：突发 30、每秒补 5；
   按 `video`：所有 viewer 合计突发 600、每秒补 200。只按 viewer 挡不住"换个
   字符串就是新桶"，只按 video 会让爆款把正常心跳一起挡掉，所以两道都要过。
   桶表最多 2 万个 key，超了整体清空（宁可短时放宽，不让表无限长）。
3. **每视频事件上限**：默认 20 万条。首次见到该视频时从库里
   `COUNT(*)` 播一次种，之后在内存递增；到顶返回 429，不再写库。
4. **保留期**：默认 90 天。写路径上最多每小时清一次
   `DELETE FROM watch_events WHERE created_at < now - 90d`。
5. **HTTP 语义**：限流/超容量统一 429 `{"error": ...}`（`ApiError::new(TOO_MANY_REQUESTS, ...)`），
   与 422（参数不合法）、404（视频不存在）、500（库坏了）分开。

### 测试

- `replayed_event_id_is_recorded_once`：同一 body 发两次，第二次仍 201 且
  `event_id` 相同；`/stats` 的 `events == 1`、`total_watched_ms == 1000`。
- `a_scripted_burst_is_rate_limited`：同一 viewer 连发 `WATCH_BURST` 条全 201，
  第 31 条 429；换一个 viewer 立即可写（限的是人，不是锁死视频）。
- `expired_watch_events_are_pruned_on_write`：先建库，直插一条 91 天前的事件，
  再上报一条新事件；`/stats` 只剩 1 条、1 个 viewer。
- `oversized_event_id_is_rejected`：65 字符 `event_id` → 422。
- 单元：`quota_counts_from_the_seed_only_once`（种子只数一次、满额首条即拒）、
  `buckets_are_per_key_and_exhaust_after_the_burst`（桶按 key 隔离、突发后耗尽）。

## 兼容性与残余风险

- `event_id` 是**可选**字段：不传就没有去重，与改动前完全一致；客户端要获得
  幂等保证需自行生成并在重试时复用。回执里的 `event_id` 仍是数据库自增 id
  （不是客户端的幂等键），未改既有契约。
- 限流状态在**进程内存**：多实例部署时每个实例各有一份预算，总量是
  `实例数 × 配额`。这是"挡脚本"而不是"计费"的定位；跨实例强一致需要 Redis，
  不在本条范围内（已在本文件记录）。
- 容量计数只增不减：保留期清理或人工删行后计数不会回退，可能提前触发上限。
  这是保守方向（宁可早拒，不放开无界写），重启后从库里重新播种纠正。
- 保留期清理挂在写路径且每小时最多一次：一个不再有上报的视频，旧明细会留到
  下一次有写入时才清。若要求"到期即删"，需要独立清理任务。
- M-12 的读取上限是 32MiB/侧：正常 FFmpeg 日志远小于此；波形 PCM 已改走文件，
  不再受该上限影响。

## 验证命令

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo test -p wxlike-media --lib --locked
cargo test -p wxlike-media --lib --locked long_audio_waveform -- --ignored   # 需要 ffmpeg
cargo test -p wxlike-video --lib --locked
cargo test -p wxlike-video --test playback_stats --locked
cargo clippy -p wxlike-media -p wxlike-video --all-targets --locked -- -D warnings
cargo check -p wxlike-server --locked
cargo fmt --all -- --check
```
