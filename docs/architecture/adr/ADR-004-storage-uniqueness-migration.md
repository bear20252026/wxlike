# ADR-004 · 唯一性由存储保证 + 版本化迁移

- **状态**：Accepted；**已实施（2026-12-28 核对）**
- **日期**：2026-12-11
- **相关**：`08 §5.2`、`10 S3-1`、`06 RC-5`、`02 R-01/R-17`

## 背景

0.4.2 修过一个真 bug：同一 `msg_id` 在消息页出现两行。根因是 `local_messages` 主键 `(conv_id, seq, msg_id)` 不保证 `msg_id` 唯一，HTTP 回显 seq 又硬编码 0。当时的修法是在 `LocalStore::append` 按 `(conv_id, msg_id)` 判重 + 加**非唯一**索引 + 回显改 `next_seq()`。

本轮复核（主控直读 `ui/src-tauri/src/store.rs:90-95`）：

```sql
PRIMARY KEY (conv_id, seq, msg_id)
-- 注释原文：用非唯一索引：老库若已存在历史重复行，CREATE INDEX 不会失败（去重在 append 内做）
CREATE INDEX IF NOT EXISTS idx_local_messages_conv_msg ON local_messages(conv_id, msg_id);
```

即：**正确性停留在应用层**，注释明确承认这是为了迁移不失败而做的妥协。同时 `user_version` 只做过 0→1 一次迁移，备份恢复还要求 schema 完全相等（`02 R-17`）。

风险面：跨进程（两实例同时 append）、`msg_id` 为空、同 `msg_id` 不同 seq（服务端重放/回填历史）都能绕过应用层判重。

## 决策

1. **唯一性下沉到 DB**：`CREATE UNIQUE INDEX ... ON local_messages(conv_id, msg_id) WHERE msg_id <> ''`（部分索引，避免空 msg_id 冲突）。
2. **迁移前先去重归并**：保留最早 seq 的行，重复行标 `dup_of` 并默认隐藏（不直接删，保留可追溯）。
3. **版本化迁移框架**：`migrations/NNN_*.sql` 只增不改、每步幂等、按 `user_version` 顺序执行、失败回滚、迁移前自动备份。
4. **备份兼容不要求 schema 相等**：读取时按列名映射，缺失列取默认值。

## 后果

**正面**：重复消息在数据库层面不可能；迁移可演进（未来加列/加表不再靠"删库重来"）；跨进程安全。

**负面/成本**：老库迁移要做一次全表归并（大库有耗时）；`append` 需处理唯一冲突（改为 `INSERT ... ON CONFLICT DO NOTHING` 并读回已有行，而不是先查后插）。

**风险与兜底**：用户老库可能已有重复行 → **必须先归并再建索引**，顺序反了迁移会失败。迁移失败必须回滚到迁移前状态并保留备份，且 UI 要提示"本地数据迁移失败"，不能静默。

## 替代方案（已否决）

| 方案 | 否决理由 |
|---|---|
| 保持应用层判重 + 非唯一索引 | 跨进程/空 msg_id/异 seq 三种情况绕不过；0.4.2 的 bug 会以另一种形式复发 |
| 直接删库重建本地消息 | 用户本地历史丢失，不可接受 |
| 用 `msg_id` 当主键 | 空 msg_id 与历史数据兼容性差 |

## 验收

1. 含重复行的老库 → 迁移后只剩一条可见，重复行可追溯。
2. 两个进程并发 append 同 `(conv_id,msg_id)` → 只有一个成功。
3. 迁移中断 → 重启后仍能起来，且提示迁移失败原因。


## 实施记录（2026-12-28 核对）

- 统一 schema 与迁移所有者：`crates/client-native/src/store/{schema,migrate,mod}.rs`；桌面 `messages.db`、原生 `client.db`、移动 `wxlike.db` 共用同一版本化迁移（`PRAGMA user_version = 2`）。
- v2 迁移：先备份 `.bak-pre-v2`，在事务内按 `(conv_id, msg_id)` 归并 `local_messages` 重复行（保留 `sent_at_ms` 最大 → `seq` 最大 → `rowid` 最大的一行，其余删除；空 `msg_id` 草稿豁免），删除旧非唯一索引 `idx_local_messages_conv_msg` 后创建部分唯一索引 `idx_local_messages_conv_msg_uniq ON local_messages(conv_id, msg_id) WHERE msg_id <> ''`；失败/回滚会还原版本、索引与数据。
- 写入路径：`ui/desktop-core/src/store/messages.rs::LocalStore::append` 已删除单连接内的"先查后插"（存在跨连接 TOCTOU），直接 `INSERT ... ON CONFLICT DO NOTHING`，由数据库唯一约束保证跨连接/跨进程只会留下一行（先到者，保留本地回显）；`unique_constraint_tests` 覆盖跨连接重复 `(conv_id, msg_id)` 与空 `msg_id` 豁免两条验收路径。
- 本 ADR 决策 2 的"标 `dup_of`"按最终实现收敛为**直接删除重复行**（迁移前完整备份保留可追溯性）；决策 4 的备份按列名映射与 `check_backup_schema_version` 版本区间校验一致。
