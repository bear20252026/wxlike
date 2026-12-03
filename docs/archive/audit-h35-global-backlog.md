# H-35 子项：Redis Streams 全局 backlog 预算与背压

审计条目：`H-35 MQ 投递语义 / 背压`（默认生产）。本批次只收口“总 backlog
无界”这一点，当时**不把 H-35 标成全部关闭**（广播语义随后单独收口，
现见 `docs/archive/audit-h35-closure.md`）。

## 问题

`crates/mq/src/streams.rs` 原来的保留策略是**每队列**阈值
（`DEFAULT_MAX_LEN = 100_000`）+ 每 256 次 ack/publish 一次 pending-aware
裁剪。队列数随 hub 数增长，单看每个队列都没超阈值，合计却是
`hub 数 × 100_000` 条常驻，没有任何上界。

而审计明确禁止拿 `XADD MAXLEN` 当答案：它按条目年龄裁，会把崩溃 hub 还没
ack 的 pending 条目删掉，等于静默丢消息（H-29 已单独收口）。所以这里要的是
**发布前拒绝**形成的背压，不是“先写进去再裁掉旧的”。

## 实现

### 额度账本（两种实现，同一语义）

```rust
#[async_trait]
pub trait BacklogBudget: Send + Sync + 'static {
    async fn reserve(&self, stream: &str) -> anyhow::Result<()>; // 满了 → Err，调用方不许写
    async fn release(&self, slots: u64);
    async fn total(&self) -> u64;
    fn pressured(&self) -> bool;                                 // 接近上限 → 保留策略转激进
}
```

- `MemoryBacklog`：`AtomicU64` + CAS 循环。检查与加一在同一步完成，两个并发
  publish 不可能一起越界；`release` 用 `saturating_sub`，重复归还不下溢。
  用于单进程部署与测试。
- `RedisBacklog`：所有 hub 共用一个计数器。
  - `reserve`：pipeline 里 `SADD wxlike:mq:backlog:streams <stream>`（登记
    队列名，供校准用）+ `INCR wxlike:mq:backlog`；`n <= max` 直接通过。
  - 超预算时先**校准**：`SMEMBERS` 拿到登记过的队列，pipeline `XLEN` 求和，
    得到真实行数；顺带 `SREM` 掉长度为 0 的队列。真实值仍小于上限就按
    `exact + 1` 重设计数器并放行——一次崩溃留下的虚账不会把发送方永久卡死。
  - 真实值也满了：`release(1)` 退回本次占额，返回
    `mq backlog budget exceeded: global limit N entries`。
  - `release` 用 `DECRBY`；失败只打日志（账本偏大由下次拒绝路径校准，宁可
    多拒一次也不多放一条）。

### 记账口径是“物理行”

`XACK` 只是把条目从 pending 集合摘掉，**行还在 stream 里**；真正释放空间的
是 `XTRIM`。所以：

| 事件 | 额度 |
|---|---|
| `publish` 成功 `XADD` 之后 | +1（写入前 reserve） |
| `publish` 连接失败 / `XADD` 失败 | −1（回滚，不让抖动永久吃掉预算） |
| `ack` | 不变（行还在） |
| `sweep` 的 `XTRIM` 返回删除条数 | −deleted |

这样 `backlog_total()` 与 Redis 里的真实占用同口径，校准值才有意义。

### 保留策略在额度吃紧时转精确

`sweep` 原来的早退条件是 `XLEN <= max_len`。额度快满时这个条件会攥死可回收
空间：已 ack 但没裁掉的行占的是真实空间，不裁就只能一直拒绝发布。现在：

- `XLEN <= max_len` **且**账本不紧张 → 仍然不裁（省一次往返）。
- 否则裁剪，且 `pressured()` 为真时把 `XTRIM MINID ~ <boundary>` 换成
  `XTRIM MINID = <boundary>`：近似裁剪按节点走，小 stream 经常一条都不删，
  账本永远收不回来；精确裁剪的边界来自 `trim_boundary`，已经保证不碰
  pending、不碰未投递，所以删这段前缀是安全的。
- 只有 `deleted > 0` 才归还额度。

### 装配

`server/src/lib.rs::build_mq_router` 的 `"redis"` 分支：

```rust
let max_backlog = std::env::var("WXLIKE_MQ_MAX_BACKLOG")
    .ok().and_then(|raw| raw.trim().parse::<u64>().ok())
    .filter(|n| *n > 0)
    .unwrap_or(wxlike_mq::streams::DEFAULT_MAX_BACKLOG);
RedisStreamsMq::connect(&url, ...)?
    .with_timeouts(...)
    .with_backlog_budget(max_backlog);
```

默认 `DEFAULT_MAX_BACKLOG = 200_000`，是单队列保留阈值（100_000）的两倍：
小于这个数，两个 hub 就能把全局额度顶满、把第三个 hub 的正常发送也拒掉
（有单测钉住这个关系）。配置项写进了 `deploy/README.md` 与
`deploy/production/wxlike.env.example`。

### 广播不再被单个 hub 的预算错误中断

`crates/net/src/mq_hub.rs::route_envelope` 的空收件人分支原来
`for other in hubs { publish(...).await? }`：一个 hub 预算满，后面所有 hub
都收不到这一帧。现在逐个投、记下第一个错误、投完再抛——错误不吞，但不会
因为一台机器吃满预算就让整轮广播停摆。

## 验证

- `cargo test -p wxlike-mq --features redis --lib`：15 passed，新增
  - `streams::tests::memory_backlog_stops_at_the_global_limit`
  - `streams::tests::memory_backlog_reports_pressure_before_it_blocks`
  - `streams::tests::publish_refuses_before_touching_redis_when_budget_is_gone`
    （地址指向 `127.0.0.1:1`，如果实现先连接，拿到的会是连接错误——用例因此
    能证明“拒绝发生在任何 I/O 之前”）
  - `streams::tests::failed_publish_returns_the_reserved_slot`
  - `streams::tests::default_budget_covers_several_hub_queues`
- `cargo test -p wxlike-mq --features redis`：15 unit + `reliable` 8 passed；
  `streams_redis` 8 个 `#[ignore]`（需 `REDIS_URL`）编译通过。
- `cargo test -p wxlike-net`：全量 unit + 24 个集成测试文件全绿，新增
  `cross_hub::one_hub_over_budget_does_not_starve_the_others`（只让 hub-b
  的队列返预算错误，hub-c 上的 carol 仍收到广播，错误仍抛给调用方）。
- `cargo fmt --all -- --check`、`cargo clippy -p wxlike-mq -p wxlike-net
  --features wxlike-mq/redis --all-targets -- -D warnings` 通过。
- `python3 scripts/count_unwraps.py --fail-on-increase --details`：70 → 70。
- `python3 scripts/platform_surface_audit.py --max-pub 0 --check-facades`：
  Platform 278 个方法，pub=0。
- `PYTHONPATH=tools/source-audit python3 -m sourceaudit authz check --root .`：
  249 routes / 249 matrix rows，fail=0。

首次推送的 CI（`46252282976`）在 **coverage** 上失败，原因不是测试挂了，而是
C11 覆盖率门槛：`server/src/lib.rs` 属安全路径，改动的可插桩行必须在 lcov 里
出现；原来的 env 解析整段写在 `#[cfg(feature = "redis")]` 块内，默认构建
（`cargo llvm-cov --workspace` 不带 feature）根本不编译那几行，于是被判
“changed lines are not instrumented”。修正：把解析规则抽成与 feature 无关的
纯函数 `mq_max_backlog_from(raw, default)`，加 `mq_budget_tests` 两个单测
（默认构建即可执行），redis 分支只调用它。

### 真 Redis 用例的边界（如实说明）

新增两个 `#[ignore]` 用例，本机与 CI 都**没有** Redis service，因此**没有
执行过**，只做了编译验证：

- `streams_backlog_budget_rejects_then_recovers`：预算 3，前三次 `XADD` 成功，
  第四次在触网前被拒且 `XLEN` 仍是 3；ack 最老一条触发精确裁剪后额度回到
  2，发布恢复。
- `redis_backlog_counts_across_instances`：两个 `RedisBacklog` 实例共用同一个
  计数器，占额/归还只断言增量（全局 key 可能被同一次运行的其他用例动过）。

它们要一条真 Redis 才能跑：

```bash
REDIS_URL=redis://127.0.0.1:6379 cargo test -p wxlike-mq --features redis -- --ignored
```

所以本批次的证据主体是**纯单元用例 + 真实代码路径**：拒绝发生在
`XADD` 之前、失败回滚、ack 不归还/裁剪归还、精确裁剪只在吃紧时启用，这几条
都有不依赖 Redis 的用例钉住。

## 边界

- **广播不进离线队列**：广播只覆盖当前在线连接与各 hub 队列，离线成员靠
  信箱/历史补拉；语义与回归用例见 `docs/archive/audit-h35-closure.md`。
- 额度是**进程内可见、Redis 内共享**的计数，不是计费口径；崩溃残留的虚账
  靠拒绝路径的 `XLEN` 校准自愈，没有额外的定时校准任务（有意为之：少一个
  后台循环，误差只影响一次判断）。
