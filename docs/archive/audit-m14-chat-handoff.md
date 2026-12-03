# M-14：聊天导入与媒体回滚的交接点

## 结论

聊天交接改成显式状态 CAS：`importing -> chat_committing -> chat_committed`。一旦进入 `chat_committing`，回滚只接受 `importing/failed` 的守卫就会拒绝删除 blob，从而消除“聊天侧已经写入、媒体侧随后把文件删掉”的窗口。默认 `NoChatSnapshot` 也不再静默吞掉包里的聊天记录：没有真实端口时，含聊天消息的备份在落盘前直接 `Unsupported`。

## 根因

旧流程 `import_chat`：

```rust
let report = self.chat.import(...)?;          // ① 聊天侧可能已写入
let c = self.db.lock();
c.execute("UPDATE ... SET state=chat_committed WHERE state=importing", ...)?; // ② 无 affected 检查
```

并发回滚在 ① 与 ② 之间看到 `importing`，会通过守卫、删掉 blob 和 file 行；② 即使 0 行也不报错，`finish_import` 再失败，聊天侧留下的就是悬空引用。

默认装配 `MediaService::open` 只装 `NoChatSnapshot`，其 `import` 返回空报告，导入看起来成功但聊天记录实际被丢弃。

## 修复

状态机（`crates/features/media/src/backup.rs`）：

- 新增 `STATE_CHAT_COMMITTING = "chat_committing"`。
- `import_chat` 先 CAS `importing -> chat_committing`，`affected == 0` 立即 `Conflict`；此时回滚守卫只认 `importing/failed`，无法再进来。
- 端口返回成功后 CAS `chat_committing -> chat_committed`，同样检查 affected。
- 端口失败时保持 `chat_committing`：`mark_import_failed` 不会把它降回 `failed`，因此只能重试/人工恢复，不能回滚删文件。
- `ChatSnapshotPort` 新增 `is_configured()`（默认 `true`，`NoChatSnapshot` 返回 `false`）；`import_backup` 在 `register_import`/落盘之前检查：包里有 `chat_messages` 且端口未配置 → `Unsupported`。

## 测试

`crates/features/media/tests/g04.rs`：

- `rollback_during_chat_handoff_is_refused`：端口卡在 import 内，主线程调用回滚得到 `Conflict`，blob 仍在；释放端口后导入 `completed`。
- `import_with_chat_messages_requires_a_configured_chat_port`：默认服务 + 含聊天消息的包 → `Unsupported`，且目标目录没有任何 blob（fail closed 在落盘前）。
- `failed_chat_import_is_not_rollbackable_and_resumes`（原 `..._rolls_back...`）：端口失败后回滚被拒、blob 保留；端口恢复后重跑 `imported=0/skipped=2`，最终 `completed`。
- `rollback_keeps_content_the_local_library_still_needs`：改用磁盘故障（第二条 put 失败）制造 `failed`，验证回滚只删 restore 引用、保留本地原件（`kept_objects=1`）。

结果：

```
cargo test -p wxlike-media --test g04 --locked
test result: ok. 33 passed; 0 failed
cargo test -p wxlike-media --lib --locked
test result: ok. 25 passed; 2 ignored
```

## 残余风险

- 媒体库与聊天库不在同一个数据库事务里，`chat_committing` 是跨域的唯一交接点；端口实现必须保证：返回 `Ok` 后聊天记录已持久化，返回 `Err` 时不留下部分写入。该契约写在 trait 注释里，但无法由媒体侧强制。
- 真实平台聊天端口仍未接线（默认 `NoChatSnapshot`）；现在会明确拒绝含聊天记录的导入，不再假装成功。接线属于 G02/G05 的后续工作。
- `chat_committing` 状态没有自动恢复器；进程在端口调用中途崩溃会停在可重试但不可回滚的状态，需要运维/后续恢复作业处理。
