# M-36：封禁必须主动关闭本 hub 的 idle WS/QUIC 连接

审计基线：`60895e18`（`AUDIT-60895e18.md:665-669`）

## 问题

平台层已经有 `GovernanceDeviceSink` / `ChannelGovernanceSink`，net 层也有
`HubHandle::disconnect_user` / `disconnect_device` 的验收；但 `server::start_stack`
从未调用 `platform.set_governance_sink(...)`，也没有消费通道命令。

结果是生产路径里封禁只做了域内 sessions/刷新链/step-up 删除与会话事件：
- 一个 idle 的 WS/QUIC 连接不会收到下一帧，所以 `ensure_not_revoked` 没有机会
  执行；
- 连接会继续挂在 hub 上，直到自然断开/超时；
- 这正是“后台封了、前端还收消息”的静默不一致。

## 修复

`server/src/lib.rs`：

- `start_stack` 创建 `ChannelGovernanceSink`，注入 `platform.set_governance_sink`；
- 启动 `drain_governance_disconnects` 后台任务，消费 `GovernanceDisconnect`：
  - `User` → `hub.disconnect_user(user).await`（本 hub 全部设备）；
  - `Device` → `hub.disconnect_device(user, device).await`；
- `Stack` 保留任务句柄，`shutdown` 时显式 abort，避免留下不可追踪的 detached task。

新增 `server/tests/governance_live_revoke.rs`：真实 `start_stack` + 文件库 +
真实 HTTP 管理端点 + 真实 QUIC 客户端。受害者只完成握手、保持 idle；管理员
`POST /api/admin/identity/users/{id}/suspend` 后断言：

- `sessions_revoked >= 1`；
- `stack.hub.conn_count(victim)` 在 8 秒内变为 0；
- 对端 `next_envelope()` 观察到连接关闭（不是只查数据库行）。

## 边界（明确写入，不再宣称超出实现）

本批实现的是**本 hub 进程内**主动撤销：封禁/撤销会话会关闭该节点上该用户的
全部连接。多 hub 部署下，其他 hub 上的 idle 连接仍依赖：

- 下一帧/下一次心跳触发 `ensure_not_revoked` 后拒绝；
- 或连接自然 idle timeout。

跨 hub 的主动广播撤销不在本批范围，也没有被测试或文档宣称。`tasks.json` 的
“WS 与 API 立即失效”应按这个边界理解：API 会话立即失效；本 hub 连接立即断开；
跨 hub idle 连接在下一帧/心跳或超时前不一定立即断开。

## 验证

```bash
cd /home/user/wxlike
cargo test -p wxlike-server --test governance_live_revoke -- --nocapture
cargo test -p wxlike-net --test governance_link
```

第一条是生产组合根的真实链路；第二条保留 hub 层“主动断开/多设备/幂等”的
底层验收，两者不互相替代。

本机已执行第一条：`1 passed; 0 failed`，耗时 1.63 s（2026-12-01，云主机）。
测试里的管理员请求与受害者 QUIC 连接都走真实端口/真实 `start_stack`，不是
对 `drain_governance_disconnects` 的单元 mock。

第二条同日执行：`5 passed; 0 failed`，覆盖多设备、单设备、未知用户幂等、
owner 隔离与端到端管理员封禁关连接。它的载波走
`HubHandle::attach_transport`（ADR-8 的 WS 路径，无 `ConnCloser`），
`PeerConn::close()` 会走 `FrameTx::close()`，即生产里的 `WsTx::close` 发
WS Close 帧；因此本批同时有 QUIC 真实端口验收与 WS 关闭链验收。
