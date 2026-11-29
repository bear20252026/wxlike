# M-04：TOFU pin 损坏时 fail closed，写入原子化

审计证据：`crates/net/src/transport.rs:202-209,214-236,261-270`（当时行号）——
pin 文件读不出来或 JSON 坏掉时静默当成空表，`save` 直接 `std::fs::write`
盖原文件。

## 根因

```rust
let pins = std::fs::read_to_string(&path).ok()
    .and_then(|s| serde_json::from_str(&s).ok())
    .unwrap_or_default();
```

`Result` 被 `.ok()` 抹平：文件不存在（首次连接，应当空表）和文件损坏
（应当拒绝）走到同一个分支。损坏一次，所有已 pin 的服务器名全部丢失，
下一次连接对眼前任意证书重新 TOFU——MITM 只要让 pin 文件坏一次就永久
绕过 pin。

写入是单次 `std::fs::write`，崩溃/断电可能留下半截 JSON；而半截 JSON 在
旧读取逻辑里又被当成空表，两个缺陷叠加。

## 修复

1. **拆开两个加载入口**（`TofuPins::load_checked` / `TofuPins::load`）：
   - `load_checked` 是信任路径：`NotFound` → 空表（首次连接）；其它 IO 错误
     → `PinStoreError::Io`；JSON 解析失败 → `PinStoreError::Corrupt`。
   - `load` 保留原语义（损坏读成空表），文档明确标注“只给诊断/测试用，
     不做信任决定”，这样现有测试与外部读取工具的 API 不变。
2. **连接路径改用严格版**：`connect_tofu` 在构造 verifier 前
   `TofuPins::load_checked(pins_path).context("pin store")?`，损坏即
   `Err`，握手不发生。错误文案带 `Delete the file to re-pin.`，给出明确
   的重新绑定动作，而不是让用户猜。
3. **原子写**：`save` 写 `<path>.tmp` → `sync_all` → `rename` 覆盖；
   rename 失败时删临时文件。崩溃点无论落在哪，旧 pin 文件要么完整保留、
   要么被完整替换。
4. **写失败回滚内存**：`check_or_pin` 先插入再落盘，落盘失败时把刚插入的
   条目删掉并报错。否则内存里“已 pin”、磁盘上没有，本进程连得上下次
   进程又从头 TOFU。

`PinStoreError` 从 `wxlike_net` re-export，调用方可以按 `Corrupt` / `Io`
分支处理。

## 测试

`crates/net/tests/tofu.rs` 新增 3 条：

- `corrupt_pin_store_refuses_to_connect`：pin 文件写成坏 JSON，`connect_tofu`
  对一个**真实可连**的 endpoint 必须 `Err`，错误里出现 `pin store` +
  `corrupt`；且失败后原文件字节不变（不能被“修复”成空表）。
  旧实现会静默清空、连接成功，所以这条稳定复现。
- `pin_store_is_written_atomically`：正常 pin 之后没有 `.tmp` 残留，
  落盘内容是完整 JSON 且能解析出 1 条。
- `load_checked_separates_missing_from_corrupt`：缺失 → `Ok(empty)`；
  写成 `[]`（类型不对）→ `PinStoreError::Corrupt`。

## 影响面

- 桌面客户端（`crates/net/src/client.rs::connect_verified`、
  `crates/net/src/diag.rs`）都走 `connect_tofu`：pin 文件损坏从“悄悄
  重新 TOFU”变成“连接失败 + 提示删文件重新绑定”。这是有意的行为变化，
  也是审计要求的 fail closed。
- `TofuPins::load` 的宽松语义保留，既有读取方（诊断、测试）不受影响。
- 首次连接（文件不存在）行为不变：仍自动 pin。
- `save` 的权限/路径不变，只多一个同目录临时文件（成功后立即 rename）。

## 验证

- `cargo test -p wxlike-net --test tofu --locked`：8 passed（原 5 + 新 3）。
- `cargo test -p wxlike-net --locked`：全量 unit + 集成文件全绿。
- `cargo clippy -p wxlike-net --all-targets --locked -- -D warnings`：通过。
- `cargo fmt --all -- --check`：通过；unwrap 70 → 70；Platform 278 / pub=0；
  authz 249/249 PASS。
- workspace 级测试与 clippy 由 CI 覆盖（见提交后的 `ci` / `security` /
  `audit` 三条 workflow）。
