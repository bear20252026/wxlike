# M-21 应用锁：总入口闸门与重启保持

审计原文（`AUDIT-60895e18.md:589`）：

> `identity.inc:101-147`、`storage.inc:17-55` in-memory flag，无中央 dispatch gate，passcode hash 仅内存。
> 修复/验收：所有敏感 dispatch 前统一 lock gate；重启/并发 IPC 测试。

## 修了什么

1. **总入口闸门**：`core_bridge/dispatch.inc::dispatch_inner` 在查路由之前先判断
   `core.is_locked() && !lock_exempt(action)`，命中即返回
   `UNAUTHENTICATED`（文案“应用已锁定，请先解锁”）。不是在每个 action 里各写一遍，
   避免新增 action 时漏掉。
2. **豁免面收敛**：只放行恢复/退出/解锁所必需的动作——
   `security.unlock`、`security.lock`、
   `identity.session.projection`、`identity.session.restore`、
   `identity.session.logout`、`secrets.status`、`app.info`、`app.capabilities`。
   其余（会话列表、消息、钱包、转发等）一律被挡。
3. **口令摘要持久化**：`secrets.migrate` 把口令摘要写进本地库 `core_kv`
   的 `lock_passcode_sha`；`open_session` 启动/恢复时读回。`CoreState` 仍是进程内存，
   但重启后 `identity.session.restore` 会从磁盘恢复摘要并重新置 `locked=true`。
4. **旧格式兼容 + 升级**：新口令使用 Argon2id + 随机盐的 PHC 字符串
   （`hash_passcode`）；`verify_passcode` 识别 `$argon2` 前缀，同时兼容历史上
   已落库的裸 SHA-256，用户下次改口令即升级。
5. **账号边界清理**：`CoreState::clear_account` 同时清 `account`、`locked`、
   `passcode_sha`；登出 `sign_out_confirmed` 删除 kv 里的 `auth_token`、`account`、
   `lock_passcode_sha`。换服务端/换账号不会继承上一个账号的锁口令。

## 测试

`ui/src-tauri/tests/lock_gate.rs::lock_gate_blocks_sensitive_actions_until_unlocked`

- 注册 → `secrets.migrate` 设置 8 位口令 → `security.lock`；
- 锁定态 `messaging.conversations.list` 必须 `UNAUTHENTICATED`，且文案含“锁定”；
- **重启**：用同一 `WXLIKE_DATA_DIR` 新建 `CoreState`/`AppState`，调
  `identity.session.restore`，再读 `identity.session.projection`，必须仍是
  `phase=locked`，敏感动作仍被挡；
- **并发 IPC**：同时发 `messaging.conversations.list` 与 `wallet.balance`，
  两条都必须 `UNAUTHENTICATED`；
- 错误口令 `security.unlock` 失败；正确口令成功；解锁后会话列表可正常调用。

`ui/src-tauri/tests/lock_gate.rs::server_switch_drops_the_old_bearer` 顺带覆盖
M-23 的锁状态不应跨 server 残留（`clear_account` 路径）。

## 边界

- 没有设置过应用锁口令的账号，`security.lock` 仍可置锁定，但解锁不需要口令——
  这是“未配置口令”的产品状态，不是绕过；设置口令后走 Argon2id 校验。
- 老版本裸 SHA-256 摘要仍可被离线猜测；本批只保证不再新写弱摘要，迁移到
  Argon2id 需要用户改一次口令（或后续强制迁移）。
