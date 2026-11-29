# H-13：管理员 session token 与 TOTP seed 的静态保护

审计基线 `60895e18`。H-13 的可达面是【默认生产 adminx】：`adminx.db` 里的
`admin_sessions.token` 与 `admin_accounts.totp_secret` 都是 raw TEXT，只有口令
走了 Argon2id。拿到一份库文件的人可以直接接管后台会话，或生成未来的动态码。

## 结论

两条凭据改成两种不同的静态形态：

- **会话 bearer**：只存 `hmac-sha256:<hex>` 带密钥摘要，原始 token 只在登录
  响应里出现一次。HMAC key 由 master key 经 HKDF-SHA256 做域分离派生
  （`wxlike-admin/session-token/v1`），与 TOTP 加密 key 不共用同一段密钥流。
- **TOTP seed**：必须能被校验逻辑还原，因此用 XChaCha20-Poly1305 信封加密，
  库里只存 `v1:<hex(nonce24 || ciphertext)>`；明文 seed 只在内存与 enroll
  响应/二维码里出现。

master key 不进 SQLite。来源优先级（精确 env 名）：

1. `WXLIKE_ADMIN_MASTER_KEY`：32 字节 hex，适合由部署平台/secret manager 注入；
2. `WXLIKE_ADMIN_MASTER_KEY_FILE`：指向一个 0600 文件；显式配置但文件不存在
   时**直接失败**，不会静默生成新 key；
3. 默认 `adminx.db.master.key`（与库同目录）：仅首启且文件不存在时生成 32 字节
   随机 key，Unix 下以 `0600` 创建；已存在时校验权限，宽于 `0600` 拒绝启动。

## 代码落点

- `crates/admin/src/secrets.rs`
  - `SecretBox::load()`：env / key 文件加载，首启生成，权限检查；
  - `SecretBox::new()`：XChaCha20-Poly1305 cipher + HKDF 派生 session key；
  - `seal_totp()` / `open_totp()`：`v1:` 信封；
  - `session_token_hash()`：`hmac-sha256:` 摘要。
- `crates/admin/src/accounts.rs`
  - `AccountStore` 持有 `Arc<SecretBox>`；`open()` 在打开库之前加载 key；
  - `insert_session()` 存摘要；`session()` / `logout()` 先哈希再查/删；
  - `totp_enroll()` 写密文；`totp_confirm()`、`verify_second_factor()`、
    `totp_disable()`、`check_mfa()` 统一经 `AccountStore::totp_secret()` 解密；
  - `open_with_secrets()` 启动时把所有 `v1:` TOTP 解一遍：key 丢失/拿错/密文
    损坏在启动阶段就失败，不会让服务“带着坏 key”跑起来；
  - `migrate_legacy_at_rest()`：旧库迁移（见下）。
- `crates/admin/src/error.rs`：新增 `AdminError::SecretProtection`，HTTP 映射
  `500 admin secret protection failure`，不泄露底层原因。

## 迁移旧值

`AccountStore::open()` 在 schema 之后、返回 store 之前，单事务执行：

1. `DELETE FROM admin_sessions WHERE token NOT LIKE 'hmac-sha256:%'`：旧 raw
   bearer 与无法反推的摘要一律删除。**升级后现有后台会话全部失效**，需要
   管理员重新登录；这是安全迁移的代价，不接受“保留旧 bearer”。
2. `SELECT ... WHERE totp_secret NOT LIKE 'v1:%'`：旧明文 seed 逐条 seal 后写回；
   已经是 `v1:` 的跳过，迁移幂等。
3. 事务提交后，若有删除或加密发生，执行 `PRAGMA wal_checkpoint(TRUNCATE)`，
   把 WAL 里可能残留的旧页截断；库连接同时设 `PRAGMA secure_delete = ON`，
   删除/覆盖时零写空闲页。

不可逆验收：迁移测试直接读 `admin_accounts.totp_secret`，断言前缀是 `v1:` 且
不再包含明文 seed；直接读 `admin_sessions` 里不存在旧 raw token；用旧 seed
仍能生成当前码并通过 `totp_disable`，证明迁移后 seed 可用而非只是“看起来变了”。

## 提交

- `51aeb01 H-13: seal admin TOTP secrets and key session digests`

## 测试

`cargo test -p wxlike-admin --lib --locked`（138 条；新增/改写的 H-13 用例）：

- `session_tokens_are_hashed_at_rest_but_still_work`：登录后库里是
  `hmac-sha256:` 摘要、不是 bearer；拿摘要当 bearer 用不能通过；logout 仍按
  bearer 工作。
- `totp_secret_is_sealed_at_rest_and_survives_restart`：enroll 后库里是 `v1:`
  密文且不含明文；drop 后重开同一库/同一 key 文件，当前码仍能 confirm 并登录。
- `legacy_plaintext_totp_is_encrypted_and_raw_sessions_dropped_on_open`：手工
  写回明文 seed 与旧 raw session，重开后 seed 变密文、旧 session 消失，旧 seed
  仍可用于 disable。
- `tampered_totp_ciphertext_fails_closed`：把密文改成非法 `v1:`，登录返回
  `SecretProtection`，不降级成“跳过 MFA”。
- `missing_master_key_for_encrypted_totp_refuses_to_open`：删掉 key 文件后重开
  含加密 seed 的库必须失败，不能悄悄生成新 key 把旧 seed 永久锁死。
- `secrets::tests::totp_roundtrip_and_wrong_key_fails_closed`：不同 master key
  不能互解；同一 bearer 在不同 key 下摘要不同。
- `secrets::tests::first_start_creates_a_private_key_file_and_reloads_it`：
  首启生成 `0600` key 文件并可重载。
- `secrets::tests::key_file_with_group_or_world_bits_is_refused`：
  0644 拒绝，0600 接受。
- `secrets::tests::malformed_key_file_is_an_error_not_a_new_key`：
  坏 key 文件不触发“换一把新 key”。

## 验证

- `cargo test -p wxlike-admin --lib --locked`：**138 passed**。
- `cargo test -p wxlike-admin --test d3_rbac_mfa --locked`：**14 passed**
  （登录、TOTP 自助绑定、无 MFA 无写权限、停用即失效等 HTTP 路径）。
- `cargo clippy -p wxlike-admin --all-targets --locked -- -D warnings`：通过。
- `cargo check -p wxlike-admin --all-targets --locked`：通过。
- `cargo fmt --all -- --check`：通过。
- `python3 scripts/count_unwraps.py --fail-on-increase --details`：70 → 70，
  持平（H-13 未新增 `unwrap/expect`）。
- `python3 scripts/platform_surface_audit.py --max-pub 0 --check-facades`：通过。
- `PYTHONPATH=tools/source-audit python3 -m sourceaudit authz check --root .`：
  249 routes / 249 matrix rows，通过。
- 全量 CI：**`46229501388` success**。`cargo test --workspace --locked`
  在 Ubuntu（19m07s）、macOS（15m42s）、Windows（33m20s）全部通过；
  `coverage`（19m11s）、`clippy`、`doc`、`fmt`、`unwrap`、`contract`、
  `pg-migration`、`desktop`、`e2e`、`performance`、`image` 同轮通过。
- security：**`46229501613` success**（authz + abuse + decode 4m01s、
  source + policy、gate）。
- audit：**`46229501372` success**（cargo audit/RustSec 15s）。

> 本地只跑了 H-13 直接相关的 lib 138 与 `d3_rbac_mfa` 14；这台 8 GiB
> 云主机的 rust-lld 同时链接多个 admin 集成测试时会吃 2 GiB+ 并卡在内存
> 压力上，因此**全量集成以 CI 的三平台结果为准**，上面已回填。

## 边界

- **没有接 KMS/HSM**。生产密钥来源是 env 或挂载的 0600 文件；默认同目录文件
  只是首启便利，生产部署应使用 `WXLIKE_ADMIN_MASTER_KEY_FILE` 指向数据库备份
  之外的 secret mount，或由编排平台注入 `WXLIKE_ADMIN_MASTER_KEY`。若合规要求
  KMS 托管与审计轮换，这一层需要另接 provider；当前实现不冒充 KMS。
- **没有实现 master key 轮换**。换 key 会让旧 TOTP 密文与旧会话摘要同时失效；
  轮换需要“用旧 key 解密、新 key 重封、会话全部重登”的离线迁移工具，未在本批
  实现。key 丢失的恢复路径是管理员重新 enroll（旧 seed 不可恢复）。
- **默认 key 文件与库同目录**。单机部署可用；若备份整目录会把 key 一起带走，
  静态加密对“只拿到库备份”的威胁仍然有效，但对“拿到整机/整目录”不构成额外
  保护。生产应按上一条把 key 放到独立挂载。
- **Unix 权限检查只覆盖 mode bits**。Windows 上没有等价的 ACL 检查；Windows
  开发机依赖目录 ACL，不宣称 0600 语义。
- **会话摘要 key 与 TOTP key 同源于一把 master key**，但经 HKDF 域分离；
  没有独立轮换会话子 key 的能力。
- **旧会话全部失效**是迁移的有意行为；没有“双读旧 raw token 一段时间”的兼容
  窗口，因为那会把 H-13 的窗口重新打开。
- 启动时的 TOTP 全量解密只覆盖 `admin_accounts`（管理员数量很小），不触碰
  `admin_oplog` 等大表；`secure_delete` 与 checkpoint 不替代数据库备份的访问
  控制。
- **升级前的历史备份仍可能含旧明文**。迁移只清理当前库/当前 WAL；旧备份、
  快照、复制副本要按备份生命周期单独销毁或限制访问，不能假设“跑过一次迁移
  就全盘加密”。
