# M-06：管理端登录退避、尝试留痕与来源地址

审计证据：`crates/admin/src/http.rs:456-490`（JSON `ip` 直接入库）、
`crates/admin/src/accounts.rs:459-491`（口令/TOTP 无尝试计数、无延迟、无锁）、
`crates/admin/src/auth.rs:264-318`（公开登录路径）。默认只绑回环，远程暴露面
小，但一旦按文档上反代就是公网入口。

## 根因

1. `AccountStore::login` 每次失败只是返回 401：没有失败计数，也没有任何延迟。
   拿到用户名后可以按网络速度无限试口令；argon2id 只让单次变慢，挡不住并行爆破。
2. `login` handler 从请求体读 `ip` 写进会话与留痕。body 是客户端自报的，
   等于让攻击者决定"这次尝试记在谁头上"，退避/审计都会失真。
3. 失败尝试完全不留痕：`admin_oplog` 只记写操作，事后查不到"谁在试"。

## 修复

**退避（`crates/admin/src/throttle.rs`，新增）**

- 键是 `user:<小写名>`，来源地址已知时再加 `ip:<addr>`。账号名做小写归一，
  否则 `Admin`/`admin` 换着写就能绕过。
- 前 5 次自由尝试；第 5 次失败起进入退避，等待 30s 起、每次翻倍、封顶 15 分钟。
  一次成功立即清零（合法用户不背别人的失败）。
- 检查在 **argon2 校验之前**：退避期内直接 429，不再白烧一次 KDF。
- 有意不做"锁死账号"：那会把"知道用户名"变成拒绝服务武器。指数退避让爆破
  成本按秒级被拖住，但不给攻击者长期锁人的能力。这条权衡写进模块文档。
- 状态是进程内的；adminx 是单进程运维面，多实例部署时 `LoginThrottle` 就是
  共享计数器的替换点，调用方不用改。

**接入（`crates/admin/src/accounts.rs`）**

- 每条失败路径（账号不存在、已停用、口令错、动态码错）都记一次失败，
  并落一行 `admin_login_attempts(name, ip, outcome, at_ms)`；退避挡下的记为
  `blocked`，成功记 `ok`。留痕写失败只打日志，绝不把 401 变成 500。
- 表在 `AccountStore::open` 的建表语句里，按 `at_ms` 建索引，写入时顺手删
  30 天前的行——攻击次数再多也不会把库撑爆。
- `recent_login_attempts(limit)` 给审计页与测试读，不返回任何凭据材料。

**来源地址（`crates/admin/src/http.rs` + `config.rs`）**

- `LoginBody.ip` 删除：body 里的自称地址不再参与任何判断（serde 默认忽略
  多余字段，老客户端继续发也不会 422）。
- `client_ip`：`WXLIKE_ADMIN_TRUST_PROXY=1` 时取 `X-Forwarded-For` 第一个
  地址（反代追加在左边），否则取 TCP 对端（`ConnectInfo`，`axum::serve`
  已改为 `into_make_service_with_connect_info`）。两者都没有就留空，
  退避仍按账号生效，只是没有 IP 维度。
- `Config.trust_proxy` 默认 false，值不是布尔就启动报错，不静默按 false。

## 测试

单元（`throttle.rs`，5 条）：前 4 次不阻塞；第 5 次起 30s、之后翻倍、封顶
15 分钟、到期放行；成功清零；账号之间互不影响；容量满时淘汰旧条目。

集成（`crates/admin/tests/m06_login_throttle.rs`，3 条）：

- `repeated_bad_passwords_are_throttled_and_audited`：5 次错口令 401 →
  第 6 次 429（消息带"秒"）→ 退避期内**正确口令也 429**；留痕恰好
  5 条 `bad_password` + 2 条 `blocked`，且 `ip` 里没有 body 自报的
  `10.0.0.x`（直接钉住"不信 body ip"）。
- `a_successful_login_resets_the_counter`：3 次失败后成功登录 200；再失败
  5 次仍是 401，第 6 次才 429——证明清零是真的。
- `throttling_is_per_account`：一个账号被退避，另一个账号正常登录。

配置（`config.rs`）：默认 `trust_proxy=false`；`true` 能开；非法值报
`BadValue`。

## 影响面

- 第 5 次失败起，第 6 次请求开始 429；退避期内的正确口令同样被挡（这是
  退避的本意）。错误消息只说"多少秒后再试"，不暴露账号是否存在。
- 会话/留痕里的 `ip` 现在只可能来自 TCP 对端或显式信任的反代头；反代部署
  必须设 `WXLIKE_ADMIN_TRUST_PROXY=1`，否则所有请求的 ip 为空（退避仍按
  账号生效）。
- 多实例部署需要把 `LoginThrottle` 换成共享实现；当前单进程语义已写进文档。

## 验证

- `cargo test -p wxlike-admin --test m06_login_throttle --locked`：3 passed。
- `cargo test -p wxlike-admin --lib --locked`：144 passed（含退避 5 条与
  `trust_proxy` 解析 1 条）；`cargo test -p wxlike-admin --doc --locked`：
  1 passed。其余集成目标（十几个测试二进制）在本机（4 核 + 网络盘）并行链接
  每个都需十几分钟且多次长时间零进展，整跑被终止；这部分由 CI 的
  `cargo test --workspace` 覆盖，不在本机结论里冒充"全量通过"。
- `cargo clippy -p wxlike-admin --all-targets --locked -- -D warnings`、`cargo
  fmt --all -- --check`：通过；unwrap 70 → 70；Platform 278 / pub=0；authz
  249/249 PASS。
