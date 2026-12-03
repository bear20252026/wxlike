# H-35 子项：设备级离线补发

审计条目：`H-35 MQ 投递语义/背压`（默认生产）。

本批次只收口“离线行是用户级，一台设备 ack 掉另一台设备的补发”这一子项，
**当时不把 H-35 标成全部关闭**（其后已整体关闭，见
`docs/archive/audit-h35-closure.md`）。

## 根因

- `offline_inbox` 只有 `user` 维度，没有设备维度。多设备投递中一台写成功、
  另一台超时，`park` 只落一份用户级行；随后任意一台设备 `ack` 就把这一行
  删掉，失败的那台再也补不到。
- `deliver_to` 只返回 `written/failed` 计数，调用方不知道“失败的是哪台设备”，
  无法按设备补发。
- `flush_parked` 按 `user` 领取，任何设备都能领走全部离线行。

## 修复

### 1. 离线行增加设备维度

`crates/net/src/offline.rs`：

- `offline_inbox` 新增 nullable `device TEXT`：
  - `NULL` = any-device 行，任一台设备可领；用于路由完全未知或旧连接没
    `ClientHello{device_id}` 的情况。
  - 非空 = 设备专项行，只允许该 `device_id` 领取。
- `OfflineStore::enqueue(user, device, frame)` 与
  `claim(user, device, limit)` 都显式带设备参数。
- `claim(Some(device))` 返回 `device IS NULL OR device = ?` 的行；
  `claim(None)` 只返回 `device IS NULL`，不会偷走别的设备的专项补发。
- 老库通过 `ALTER TABLE ... ADD COLUMN device TEXT` 迁移；历史行保持
  `NULL`，继续按 any-device 语义补发，不会被误绑到某台设备。
- 新索引 `idx_offline_user_device(user, device, id)`。

### 2. 投递结果按设备记账

`crates/net/src/mq_hub.rs`：

- `DeliveryWrite` 从 `{written, failed}` 改为
  `{written, failed_devices, failed_unknown}`。`deliver_to` 用
  `conn_devices` 把失败连接映射回 `device_id`，去重后返回。
- `deliver_here`：
  - 所有在线设备都写成功才直接返回；
  - 否则对每个 `failed_devices` 落一条设备专项行；
  - 有 `failed_unknown` 或没有任何在线连接时，再落一条 any-device 行。
- 客户端按 `msg_id` 去重，设备专项行与 any-device 行的重复副本不会重复展示。
- push hook 只按用户触发一次；多行入队失败时已成功的行保留，并返回 `Err`，
  outbox 不会提前退休。重试产生的重复帧由 `msg_id` 去重吸收。

### 3. 领取路径

`flush_parked` 把 `ClientHello` 的 `device_id` 传给 `claim`：

- 已认领设备的连接只领 any-device + 自己的专项行；
- 空 `device_id` 的旧连接只领 any-device 行，不能截走别的设备的补发。

`ack` 仍是 `(row id, claim_token)`：一台设备只能删自己领到的行，成功设备
不会因为“已经收到”而删掉失败设备的专项行。

## 验证

- `cargo test -p wxlike-net --lib --locked`：**61 passed**，新增
  - `offline::tests::memory_device_rows_are_scoped`
  - `offline::tests::sqlite_device_rows_survive_reopen_and_legacy_rows_stay_any_device`
  - `mq_hub::delivery_tests::failed_devices_and_unknown_connections_get_separate_rows`
- `a_partial_multi_device_write_parks_a_durable_copy` 改为验证“一台成功、
  一台超时”只给失败设备落行，成功设备 claim 不到。
- `cargo test -p wxlike-net --test offline_reconnect --test delivery_outbox --locked`：
  7 passed（3 + 4）。
- `cargo clippy -p wxlike-net --all-targets --locked -- -D warnings`：通过。
- `cargo fmt --all -- --check`：通过。
- `cargo test -p wxlike-net --locked`：全量 unit 61 + 24 个集成测试文件全绿。

## CI

代码提交 `073f89f`：

- ci `46242682669` success：Windows test 28m39s、Ubuntu 18m25s、
  macOS 19m15s、coverage 19m18s；clippy、doc、fmt、unwrap、contract、
  pg-migration、native、e2e、performance、image 全绿。
- security `46242682611` success。
- audit `46242682628` success。

## 边界

- 多设备多行入队不是单事务；中途失败可能留下部分行，重试会重复入队，靠
  `msg_id` 去重。调用方仍收到 `Err`，不会误退休 outbox。
- 每用户 `cap_per_user` 仍是用户级总行数；设备很多时最旧的专项行仍可能被
  容量淘汰。这是既有上限语义，本批次未改成“每设备独立上限”。
- **广播只覆盖在线连接**，不给离线收件人落队列；权威状态依赖信箱/历史
  补拉。这条已作为语义决策被用例钉住（`offline_reconnect::
  a_broadcast_is_not_parked_for_offline_members`）。
- **Redis Streams 全局 backlog 预算**：`docs/archive/audit-h35-global-backlog.md`。
- H-35 已整体关闭，见 `docs/archive/audit-h35-closure.md`。
