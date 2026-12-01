# M-34：WP-13 benchmark 不再用残缺 tally 判 PASS

审计基线：`60895e18`（`AUDIT-60895e18.md:655-659`）

## 问题

旧 `scripts/bench_hub.rs`：

- 只给 `i % 10 == 7` 的 receiver 起 read task；其余约 8,000 条连接没有读侧，
  服务端记录的 `connection lost: timed out` 不会进入 tally。
- `Tally` 只有 `delivered` / `disconnected`，read error 才加一；send 失败虽计数，
  但 connect failure 只打印、不进入 verdict。
- verdict 是 `disconnected == 0 && p99 < budget`，delivery gap 不失败。
- `docs/bench/wp13_hub_raw.txt` 因此出现 8,500 条 timeout，表格仍是
  `involuntary disconnects=0 / PASS`。

## 修复

`scripts/bench_hub.rs`：

1. **每条连接**都 spawn read task，包括 silent client；idle read timeout 会计入
   `read_errors`。
2. `Tally` 拆成 `read_errors` / `send_errors` / `connect_failures`；输出同时写
   read/send errors 与合计 involuntary disconnects。
3. 新增纯函数 `verdict(connect_failures, read_errors, send_errors,
   dead_connections, delivered, offered, p99, budget)`；任一项非零、
   `delivered != offered` 或 p99 不达标都返回 FAIL。
4. drain 从固定 2 秒改成最多 10 秒等待 `delivered >= offered`；仍缺消息则失败。
5. 增加 `#[cfg(test)]`：7 个断言覆盖成功、connect/read/send 错误、dead
   connection、丢消息、p99 等于预算（严格小于）。

`docs/bench/wp13_hub.md` 明确作废旧 PASS；`docs/bench/p3_mailbox.md` 删除
“p99 9ms + 12.7ms = 全链路上界”的错误口径。

## 验证

```bash
cd /home/user/wxlike
cargo test -p wxlike-net --example bench_hub          # 7 assertions, 1 test passed
BENCH_CONNS=300 BENCH_RATE=200 BENCH_SECS=8 \
  cargo run --release -p wxlike-net --example bench_hub
```

本机实现后已跑一次 **debug 冒烟**（不是验收数据）：

```bash
BENCH_CONNS=200 BENCH_RATE=200 BENCH_SECS=5 \
  cargo run -p wxlike-net --example bench_hub
```

结果：200/200 连接、0 连接失败、1,000/1,000 投递、read/send/dead 均为 0、
p99 8 ms、debug verdict PASS。它只证明新 harness 的计数与判定链路能跑通；
debug 的 p99 预算是 300 ms，不能替代 release 的 50 ms 全量验收。

修复后的 harness 在任一连接出现 timeout/close、发送失败、连接失败或
`delivered != offered` 时都会输出 `verdict: FAIL`，不会再出现“日志里几千条
timeout、表格仍 0 disconnect / PASS”。

全量 10,000 连接 / 1,000 msg·s / 60s 需要在目标机重新跑；本批不把旧的
2026-10-16 数字当作新证据，也不宣称新的全量 PASS。`docs/bench/wp13_hub_raw.txt`
保留为旧 harness 的反例，不再作为验收依据。
