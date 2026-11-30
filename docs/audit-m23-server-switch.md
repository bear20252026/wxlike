# M-23 换服务端必须丢旧 bearer

审计原文（`AUDIT-60895e18.md:599`）：

> `app_state.rs:281-285`、`ui/src/web/session.ts:29-37,117-131` API 层已证；
> 普通 logged-in UI 完整 runtime 路径待确认。
> 修复/验收：server origin 改变即清 token；跨 server 不发送旧 bearer。

## 修了什么

1. **origin 归一化后再比较**：`AppState::set_server` 去掉末尾 `/`，只有 origin
   真正变化才动作；同 origin（只差尾斜杠）不清凭据。
2. **变化即重建 HTTP 客户端**：`Http::new(new_base)` 替换旧 `Http`，旧 token
   随旧 `Http` 一起消失；同时删除本地库 `core_kv` 的 `auth_token`、`account`，
   重启/restore 不会把旧服务器的票捡回来。
3. **返回值显式化**：`set_server` 从 `()` 改为 `bool`，调用方知道是否真的切换。
4. **命令层同步清核心账号投影**：`commands.rs::set_server` 增加
   `tauri::State<CoreState>` 参数；`set_server` 返回 `true` 时调用
   `core.clear_account()`，清账号、锁定态、应用锁口令摘要，避免 UI 仍显示
   “已登录”而下一条操作带着旧身份。
5. **不覆盖同 origin 的 token**：同 origin 调用是幂等的，不清 token、不重建
   客户端。

## 测试

`ui/src-tauri/tests/lock_gate.rs::server_switch_drops_the_old_bearer`

- 设 `set_auth_token("token-from-old-server")`；
- `set_server("http://127.0.0.1:8100")` 返回 `true`，`auth_token()` 必须为 `None`；
- 再设 token，`set_server("http://127.0.0.1:8100/")` 返回 `false`，
  token 必须原样保留（同 origin 不误清）。

`commands.rs` 的 `clear_account` 路径由 M-21 的重启/账号边界测试共用：
`clear_account` 会同时清 `locked` 与 `passcode_sha`，不会把旧账号的锁带到新
服务端。

## 边界

- 只切 HTTP 控制面 origin；如果未来 hub 地址与 HTTP 分离，`set_server` 需要
  同时重连/清 hub 凭据，本批未改 hub 连接生命周期。
- 本地消息库仍是同一个 `messages.db`，换 server 后历史本地消息不会自动清空；
  这是产品数据保留策略，不是凭据泄露。真正的跨服务器隔离需要独立数据目录/
  账号作用域，另立审计项。
