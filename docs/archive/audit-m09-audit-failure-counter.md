# M-09：留痕写入失败计数重启归零

审计基线 `60895e18`；本条对应 `AUDIT-60895e18.md` 的 M-09（Medium）。

## 根因

`g14_audit` 的哈希链只能证明"链上的行没被改过"，不能证明"每个该写留痕的动作都写上了"。
后者靠 `Store::audit_write_failures` 这个计数器兜底：`append` 失败时 `note_write_failure`
把它 +1，`/api/g14/audit/verify` 的 `append_failures` 字段把它报出来。

问题在于这个计数器只是 `Arc<AtomicU64>`，`Store::prepare` 里 `AtomicU64::new(0)`：
进程一重启，之前丢过的动作就再也看不见了。而"留痕写失败"往往和进程异常退出、
磁盘满、库损坏这些事件同源——恰恰是最需要跨重启保留的证据。审计原文还指出
`jobs.rs::health_summary` 根本不读这个计数：健康面在"有动作没记上"时仍然报 `ok: true`。

## 修复

### 持久化（migration 0004）

新增 `crates/admin/migrations/0004_audit_failures.sql`，单行表：

```sql
CREATE TABLE IF NOT EXISTS g14_audit_failures (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    failures   INTEGER NOT NULL DEFAULT 0,
    last_at_ms INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO g14_audit_failures (id, failures, last_at_ms) VALUES (1, 0, 0);

PRAGMA user_version = 4;
```

`CHECK (id = 1)` 让"只有一行"成为数据库约束，不靠应用层自觉。
`0004_audit_failures.down.sql` 只删这张表、版本回 3。`SCHEMA_VERSION` 3 → 4，
`MIGRATIONS` 追加 `(4, UP_SQL_V4)`，`rollback_all()` 反序多执行一条。

### 计数与持久化同一次临界区

`Store::note_audit_write_failure` 改成 `fn(&self, conn: &Connection) -> u64`：

- 先 `fetch_add`（内存值是本进程的权威计数，永远不因持久化失败而回退）；
- 再用**调用方已持有的连接**写 `UPDATE g14_audit_failures SET failures, last_at_ms`。

签名带 `conn` 是必须的：失败发生在 `AuditLog::append` 的 `self.store.lock()` 临界区里，
方法里再 `lock()` 会自锁。持久化本身是**尽力而为**——写留痕都失败了，这次 `UPDATE`
也可能失败；那就打 `error!` 并保留内存计数，不能因为"记不上失败次数"把原始错误吞掉。
`AuditLog::note_write_failure` 相应多收一个 `&Connection` 参数，唯一调用点传同一个守卫。

`Store::prepare` 在迁移之后读一次 `failures` 作为原子初值：重启后计数从库里接着数。
`audit_write_failures()` 的语义不变（累计值），只是不再是"本进程启动以来"。

### 进健康面

`HealthSummary` 新增 `audit_write_failures: u64`，并把

```rust
ok: chain.broken_at.is_none()
```

改成

```rust
ok: chain.broken_at.is_none() && chain.append_failures == 0
```

链断了是事故；链自洽但有写失败同样是事故——有动作没留下追责记录。
`exposed` 文案同步写明"留痕写入失败数（跨重启）"。
`/api/g14/audit/verify` 的 `ChainReport.append_failures` 自动获得持久化语义，
返回结构与字段名未变。

`/health`（进程存活探针）**不**接这个计数：它是 liveness，不是"审计完整性"；
把一次写失败变成 503 会让编排器重启一个其实健康的进程，反而扩大故障。
审计完整性属于 `/api/g14/health/summary` 这一层。

## 测试

- `store::tests::audit_write_failures_survive_a_restart`：文件库记两次失败 → 关闭 →
  重新 `open`，`audit_write_failures() == 2`，库里 `failures` 也是 2。
- `jobs::tests::health_summary_goes_not_ok_when_an_audit_write_was_lost`：空链记一次失败 →
  `audit_chain_ok == true`（链本身自洽）但 `audit_write_failures == 1`、`ok == false`；
  同时断言 `exposed` 文案包含"留痕写入失败数"。
- 既有 `health_summary_exposes_counts_and_never_secrets` 追加
  `audit_write_failures == 0`，把"正常情况下健康面必须是 0"也钉住。
- 既有 `rollback_then_migrate_again` 遍历 `MIGRATIONS`，顺带覆盖 0004 的回滚与重放；
  `newer_schema_is_refused_instead_of_guessed` 仍然用 `PRAGMA user_version = 9` 验证拒绝。

## 影响面

- 只动 adminx 自己的库（`WXLIKE_ADMIN_DB`），平台库与 PG profile 不受影响。
- 每次留痕写失败多一次 `UPDATE`（失败路径才会发生），正常路径零开销。
- 迁移无数据回填：老库（v3）只建表并插入 0，重启后从 0 开始累计。
- 进程模型假设不变：adminx 是这份库的唯一写者（`store.rs` 模块文档既有约定）；
  多进程同时写会让 `failures` 互相覆盖，但那个部署形态本来就不被支持。

## 已知边界

- 持久化是尽力而为：如果失败原因是"整个库不可写"，这一次 `UPDATE` 也会失败，
  该次失败只存在于内存与日志里。要更强保证需要独立于主库的审计通道（例如
  append-only 文件 + fsync），属于架构级改造，不在本条 Medium 范围内。
- 计数只增不减：没有"运维清零"入口。清空等于抹掉"曾经丢过动作"的事实，
  真要做也只能新建一条带 actor/reason 的留痕记录，而不是 `UPDATE ... SET 0`。
