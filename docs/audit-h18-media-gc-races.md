# H-18：媒体对象 GC、restore 与重传的竞态

审计基线 `60895e18`。H-18 的三个独立缺口都在 `crates/features/media`：

1. `gc_object` 在事务里把对象置为 `deleted` 后先释放 SQLite 锁，再物理删
   文件；这中间新的 upload/restore 可以读到旧状态。
2. `restore_file` 只要求文件行存在，不要求 `media_object.status='ready'`；
   对已删除对象恢复会挂出一条取不出字节的文件行。
3. `finish_upload` 的 `ON CONFLICT DO NOTHING` 对已 `deleted` 的对象什么
   都不做，后续却继续插 `media_ref`/`media_file`，形成一个指向已删除对象的
   引用。

## 修复

### 对象生命周期锁

`MediaService` 新增 `object_lifecycle: Mutex<()>`（`crates/features/media/src/lib.rs`）。
它不替代 SQLite 锁：DB 事务仍然短、仍然在文件 IO 前释放；这把锁专门覆盖
“元数据已提交、blob 尚未 unlink”的窗口。

持有该锁的路径：

- `gc_object`：从引用计数事务到 `store.delete()` 完成；
- `restore_file`：对象 ready/字节存在检查 + 文件行 CAS + 引用插入；
- `finish_upload_locked`：对象状态检查 + `media_object`/`media_ref`/
  `media_file`/`media_upload` 同一事务；
- `purge_file`：删除文件行与文件引用的短事务，随后再调用 `gc_object`；
- `add_reference`、`create_share`：先拿锁，再授权/插入，避免新引用落在
  已标记删除但尚未 unlink 的对象上。

`gc_object` 的顺序改为：

1. 引用计数事务（active refs + 所有 file 行 + 未过期 share）为 0；
2. `status='ready' -> 'deleted'` 提交；
3. 保持生命周期锁，执行 `store.delete()`；
4. 释放锁，再 `purge_derived_for_source()`（派生对象自己再来拿锁）。

如果第一次 unlink 失败，对象留在 `deleted`，下一次 `gc_object` 会以
`status='deleted'` 的幂等路径重试 unlink；不会回到 `ready` 却被当成可用。
如果对象在锁内被另一个 upload 重新发布，`gc_object` 看到 `ready` 或看到
新 file/ref，不会删除。

### restore

`restore_file` 现在在生命周期锁内：

- 读 `media_object`，要求 `status='ready'`；
- 确认 `store.size()` 真的存在；
- 在一个 `BEGIN IMMEDIATE` 事务里用
  `UPDATE media_file ... WHERE trashed_at IS NOT NULL` 做 CAS；
- `changed == 0` 返回 `NotFound`，不再继续插引用；
- 只有 CAS 成功才插入 file 引用并提交。

因此已删除/字节缺失的对象恢复返回 `410 Gone`，不会产生“文件行已恢复、
对象不可读”的半套状态。

### 重传

`finish_upload_locked` 先检查已有对象：

- 不存在 → 正常插入 `ready`；
- `ready` → 保留原 owner/mime（幂等去重路径）；
- `deleted` 且字节仍在 → 在事务里把状态改回 `ready`、清 `deleted_at`，
  再挂引用/文件行；
- `deleted` 且字节已不在 → `410 Gone`，不插任何引用。

`upload_complete` 的 `existed` 从“行存在”收紧为“行 ready **且** store
里真有字节”，避免把已删除对象算成秒传命中。

## 测试

新增（`crates/features/media/tests/g04.rs`）：

- `reupload_revives_a_gc_deleted_object`：purge 删除对象后重传同内容，断言
  `newly_stored=true`、对象回到 ready、字节可取、授权可读。
- `restore_refuses_an_object_marked_deleted`：文件 trash 后直接改库把对象
  标成 deleted，restore 返回 `Gone`，文件行仍是 trashed、没有 active file
  引用。
- `upload_waits_for_gc_unlink_and_never_leaves_a_dangling_file`：自定义
  `GcBlockStore` 把 `delete` 停在 unlink 入口；第二个上传在 GC 窗口里完成
  时只能等锁，GC 释放后要么返回 `Gone` 并重试成功，要么直接成功；最终
  对象 ready、字节存在、只有一条文件行。

## 验证

- `cargo test -p wxlike-media --locked`：**68 passed / 1 ignored**
  （lib 23、g04 31、http_api 5、instant_upload 5、migration_registry 4）。
- `cargo clippy -p wxlike-media --all-targets --locked -- -D warnings`：通过。
- `cargo fmt --all -- --check`：通过。
- `cargo check -p wxlike-media --all-targets --locked`：通过。

## 边界

- 生命周期锁是**进程内**的；它覆盖同一 `MediaService` 的并发调用，不冒充
  跨进程/跨副本的分布式 CAS。生产若多进程共享媒体目录，需要数据库行版本
  或对象存储的条件删除；当前部署是单进程媒体服务，锁的覆盖面对应实际可达
  路径。
- 恢复测试里的“已删除”状态由测试另开 SQLite 连接制造，模拟 GC 已经提交
  但文件行仍在的窗口；没有真实断电/崩溃注入。
