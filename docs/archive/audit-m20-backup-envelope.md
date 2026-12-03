# M-20 备份：加密 envelope + 导入校验 + 原子替换

审计原文（`AUDIT-60895e18.md:584`）：

> `ui/src-tauri/src/core_bridge/storage.inc:82-186` base64 export 含 bearer/messages/drafts；
> `support_session.inc:34-42` token 持久化；import 只查 confirmation text 和 SQLite magic，
> 无 account/schema/size 校验就替换 live DB。
> 修复/验收：加密 envelope + account/schema/size 校验 + 原子替换。

## 导出

- 备份不再返回原 DB 的 base64。先生成 `messages.db.backup-src` 副本，在副本里
  `DELETE core_kv('auth_token')` 与 `DELETE core_kv('lock_passcode_sha')`，确保
  bearer 和应用锁摘要不会进备份；正文仍保留，但只在密文里。
- 用 ChaCha20-Poly1305 加密副本，密钥是本机 `backup-device.key`
  （32 字节随机，`write_private` 0600）；密钥不随备份文件走。
- envelope 是 JSON（`wxlike-backup-v2`）：
  `format/version/account_id/schema_version/plaintext_size/digest/nonce/ciphertext/created_at_ms`。
  对外仍返回 `base64`（base64(JSON envelope)），UI 的保存/读取流程不变。
- AAD 绑定 `format + version + account_id + schema_version + size + digest`，
  改任何字段都会导致解密失败。
- 上限仍是 64MB 明文；外层 base64 长度先做上限检查，避免超大输入先分配内存。

## 校验

`backup.verify` 和 `backup.import` 都重新解密并做同一组检查，不依赖上一次 verify：

1. **大小**：`plaintext_size` 必须 1..=64MB，实际解密长度必须相等。
2. **摘要**：解密后 SHA-256 必须等于 envelope 的 `digest`。
3. **账号**：envelope 的 `account_id` 必须等于当前核心账号；导入时还要求
   DB 内 `core_kv.account.user_id` 也是同一账号。
4. **结构**：envelope 的 `schema_version` 必须等于
   `LOCAL_SCHEMA_VERSION`（当前 1）；DB 的 `PRAGMA user_version` 同样必须是 1，
   且 `quick_check=ok`、`local_messages` 表存在。
5. **旧格式**：裸 SQLite base64 不再因 magic 通过；`verify` 返回
   `valid=false`，`import` 返回 `VALIDATION`。

`LocalStore::open` 现在负责 schema 版本：
`PRAGMA user_version` 高于当前版本直接拒绝打开；低于当前版本升级到 1。
备份副本和导入文件都因此带明确结构版本。

## 原子替换

`act_backup_import`：

1. 校验/解密后写 `messages.db.import-tmp`（`create_new` + `sync_all`）。
2. 关闭本地库与 outbox（`AppState::close_local`），删除旧 `-wal/-shm`。
3. 旧库 rename 到 `messages.db.pre-import`，tmp rename 到 live path，
   `sync_parent_dir`（Unix）。
4. `reopen_local` 成功才删除旧库；失败则删除新库、把旧库 rename 回来并重开。
5. 成功后发 `search.invalidated`。

这样不会出现“替换到一半、reopen 失败、本地库不可用”的状态。

## 测试

`ui/src-tauri/tests/backup.rs::backup_is_encrypted_and_import_is_account_schema_size_checked`

- 建库写一条可识别消息，`backup.create` 后外层 JSON 不含
  `SQLite format 3`/消息正文，且 `format/account/schema` 正确；
- `backup.verify` 有效；翻转密文一个字节后 verify 为 false、import 为
  `VALIDATION`，live DB 不变；
- 正确 import 后消息仍在，且 `auth_token` 不在导入后的库里；
- 换第二个账号后同一备份 verify 为 false、import 为 `VALIDATION`；
- 旧裸 SQLite base64 verify 为 false、import 为 `VALIDATION`。

## 边界

备份密钥留在本机，因此备份目前只能在本机创建/恢复；换机恢复需要后续把
`backup-device.key` 换成用户口令派生密钥（或恢复码）。本批先把“明文 bearer +
弱 import”堵住，未把备份做成跨设备可移植格式。
