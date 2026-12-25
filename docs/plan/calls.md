# G09 通话 / 直播桌面端落地计划与实现说明

> **历史实施记录（非现行计划）**：现行架构与执行计划以 [architecture/current-state.md](../architecture/current-state.md) 与 [architecture/roadmap.md](../architecture/roadmap.md) 为准；本文保留作模块契约/证据参考。

> 范围：G09-01 ~ G09-05（PARTIAL 卡）+ 桌面端通话 UI。
> 所有权：仅写 `crates/rtc/**`、`crates/features/calls/**`、
> （`crates/sfu/**` 已在 #671 归档至 `archive/sfu/**`，不再是活跃写区）
> `apps/desktop-web/src/features/calls/**`、`integration-requests/G09/**`、
> `docs/plan/calls.md`，以及**新建** `ui/src-tauri/src/core_bridge/domains/calls.inc`。
> 未改 `dispatch.inc`、`support_state.inc`、`shell/**`、根 `Cargo.toml`、`server/src/lib.rs`、
> `crates/api/**`、`contracts/lock-policy*`、`scripts/**`。未 commit / 未 push / 未 reset。

## 1. 每张 G09 卡现在实现了什么

### G09-01 唯一 RTC 引擎可行性门禁（LiveKit sidecar 未接）
- 既有服务端门禁 `wxlike-rtc::compat`（`EngineGate`/`EngineDecision`）与
  `wxlike-rtc::room::engine::MediaEngine` 保持不变，未另起一套。
- 新增桌面编排侧端口 `wxlike-features-calls::engine`：
  - `RtcEnginePort` trait（start/accept/reject/end/set_muted/list_tracks）。
  - `LiveKitSidecarAdapter`：通过 `SidecarProbe` 探活；缺省 `UnavailableSidecarProbe`
    恒为“sidecar 未部署/未配置”，`status().available=false` 并带原因；探活失败时所有
    通话方法返回 `EngineError::Unavailable`，探活通过但媒体接线未实现返回
    `EngineError::NotImplemented`，**不产生 media_connected=true 的假句柄**。
  - `ColdStandbyStr0mAdapter`：ADR-25 冷备，`online_rooms_supported=false`，在线通话方法
    恒返回 `EngineError::ColdStandby`。
  - `select_engine(&dyn SidecarProbe)` 只在探活通过时给可用状态，否则给不可用原因。
- 桥碎片 `rtc.*` 目前不直接拉起 sidecar；真实进程/HTTP 探活与媒体 SDK 接线仍待 R1/G10。

### G09-02 呼叫信令与成员状态机
- 新增 crate `wxlike-features-calls`（`crates/features/calls`）：
  - `call_state.rs`：本端状态机 `idle→ringing→connecting→connected→ended`，覆盖
    呼出/呼入、接听（同设备幂等、异设备 `AnsweredElsewhere`）、拒接、撤回、挂断（幂等）、
    成员加入/离开/拒接、振铃超时/建连超时、对端离开、外部强制结束；终态不复活（迟到事件
    `AlreadyEnded`）。`CommandGuard` + `command_in_flight` 做命令在途重入保护，
    `CallRegistry`（`Mutex<HashMap<call_id, machine>>`）做跨通话并发兜底，拒绝并发第二通。
    **只有 `media_connected()`（真实媒体报告）才进入 connected**，本地无“模拟接通”。
  - `snapshot.rs`：`CallSnapshotStore` trait（save/load/list_recent）+
    `InMemoryCallSnapshotStore`；`UnavailableSnapshotStore` 显式 `NotImplemented`
    （桌面 SQLite 快照适配器待 G00/G10），不写假持久化。
- 服务端权威裁决沿用 `wxlike-rtc::call_session`（多设备 CAS、忙线、令牌代次、通话记录），
  未重复实现；本 crate 只做桌面本地投影。
- 桥碎片提供 `call.invite/accept/reject/cancel/end/session.state/records.list`，
  经 `authed_json` 代理 calls-v1 服务端路由（G00 挂载后生效；未挂载时 404/501 如实回错）。

### G09-03 媒体轨、设备与 TURN
- `crates/rtc/src/device_port.rs`：`DeviceEnumerator` trait（enumerate/select/permission_state）
  + `NativeDeviceBridge` 缺省适配器，原生桥未挂载时返回 `BridgeUnavailable`（不返回空列表
  冒充“无设备”）；`require_devices` 把“枚举成功但为空”翻译成 `NoDevices`，供 UI 显示
  “无可用麦克风：<原因>”。
- `crates/rtc/src/turn_config.rs`：`TurnConfig`/`TurnConfigSource` + `EnvTurnConfigSource`
  （`WXLIKE_TURN_URL`/`WXLIKE_TURN_SECRET`/`WXLIKE_TURN_TTL_SECS`，缺失即 `NotConfigured`，
  不生成空 urls 假配置）；`TurnRelayPort`/`TurnRelay` fail-closed 签发短期 ICE 凭据，
  未配置时 `ice_servers/credentials` 恒报错。复用既有 `turn_auth::issue`。
- 桥碎片：`rtc.device.list`（本地，NOT_IMPLEMENTED，原因指向 G10/G12）、
  `rtc.device.select`（代理 `POST /api/devices/select`）、
  `rtc.turn.credentials`（代理 `POST /api/turn/credentials`）、
  `call.track.list`（本地轨道枚举，NOT_IMPLEMENTED）、
  `call.track.mute/switch`、`call.camera`（代理 tracks/mute|switch）。

### G09-04 媒体 E2EE、录制与权限
- `crates/rtc/src/e2ee_port.rs`：`KeyDistributionPort`（propose/distribute/rotate/remove_member）
  + `UnavailableKeyChannel`（REQ-G00-key-distribution 未合入，全部 `NotImplemented`）；
  `E2eeGate` 组合 `MediaKeyRing`（算法层，既有 `e2ee.rs`）与分发通道，仅两者就绪才报
  `E2eeStatus::Active`，否则 `Unavailable` 并带原因，不宣称端到端加密。
- `crates/rtc/src/recording_port.rs`：`RecordingAuthorizer` + `DenyAllRecordingAuthorizer`
  （授权服务未接入前 fail-closed 拒绝）、`RecordingPermissionGate`；
  `UnavailableRecordingSink` 实现 `RecordingSink`，begin/write/finish 明确失败，
  不返回编造的 `RecordingArtifact`。成员同意仍由既有 `recording::RecordingSession` 负责。
- 桥碎片：`rtc.e2ee.status`（本地 NOT_IMPLEMENTED）、`rtc.e2ee.key.rotate`、
  `rtc.recording.request/consent/stop`（代理 `/api/calls|recordings`）。

### G09-05 直播、观看与恢复
- `crates/rtc/src/live_viewer.rs`（观众端观看状态机，与服务端 `live_session`/`sfu::live`
  分工，不重复服务端裁决）：`idle→connecting→buffering→playing`，断流
  `stalled/reconnecting`（指数退避 500ms 起、封顶 8s、最多 5 次、宽限 30s），
  重连成功必须重新缓冲（不直接 playing），自动播放策略 `awaiting_gesture`，
  主动离开/停播 `ended`。`LiveMediaPlane` trait + `UnimplementedLiveMediaPlane`
  （媒体平面缺失时 `confirm_playing` 返回 `MediaPlaneNotImplemented`，绝不伪造播放）。
- 桥碎片：`call.live.watch`（别名 `live.watch`）、`call.live.leave`、`call.live.stop`，
  代理 `/api/live/{stream_id}/watch|leave|stop`。
- 前端 `LiveWatchPage.tsx` 投影上述阶段与重连策略，媒体未接入时显示真实原因。
- 原 `crates/sfu` 本轮**未改代码**（#671 已归档至 `archive/sfu/`）：`sfu::live::LiveRoom` 已有主播/连麦发布门禁与停播清理；
  观众侧观看/恢复状态机按任务归属落在 `rtc::live_viewer`。

### 桌面端通话 UI（`apps/desktop-web/src/features/calls/`）
- `actions.ts`：自有 action id 目录（`CALL_ACTIONS`）+ params/data 类型；**未改 shell ACTIONS**。
- `core-client.ts` + `use-calls-client.ts`：只经 `useCoreAction()` → `call.*`/`rtc.*`，无 fetch/raw IPC。
- `CallWorkspace.tsx`：拨号表单、呼入、呼出振铃、连接中、通话中、被拒、超时、结束、媒体错误态；
  仅在服务端回 connected 后进入通话中，静音/摄像头仅在 action 成功后翻转。
- `CallRecordsPage.tsx`：通话记录列表（空列表即空，错误原样展示）。
- `DevicePanel.tsx`：设备枚举/选择、TURN 凭据、E2EE 状态；缺失显示桥返回原因。
- `LiveWatchPage.tsx`：直播观看/重连/手势/离开/停播。
- `index.ts`：barrel 出口。
- 既有 `CallPanel.tsx`/`api.ts`/`model.ts`/`session.ts`/测试**未改**（旧 HTTP 版仍被
  `calls.test.tsx`/`calls-resume.test.tsx` 锁定）；新页面是并行的 core_dispatch 层，供 W1 挂载。

## 2. 明确的 adapter / NOT_IMPLEMENTED / 未做

| 能力 | 位置 | 状态 |
| --- | --- | --- |
| LiveKit sidecar 真实探活/拉起/媒体 SDK | `features/calls::engine`、桥 | adapter 已写，缺省 `Unavailable`/`NotImplemented`，待 R1/G10 |
| str0m 在线通话 | `features/calls::engine::ColdStandbyStr0mAdapter` | 明确拒绝（ADR-25 冷备） |
| 原生设备枚举/采集 | `rtc::device_port::NativeDeviceBridge` | `BridgeUnavailable`，待 G10/G12 |
| TURN 配置注入 | `rtc::turn_config` | 端口+env 源+fail-closed relay 已实现；真实 ops 注入与媒体引擎接线待 G00/G10 |
| E2EE 密钥分发通道 | `rtc::e2ee_port::UnavailableKeyChannel` | `NotImplemented`（REQ-G00-key-distribution） |
| 录制发起者授权服务 | `rtc::recording_port::DenyAllRecordingAuthorizer` | fail-closed 拒绝，待 G04/权限服务 |
| 录制存储 sink | `rtc::recording_port::UnavailableRecordingSink` | `NotImplemented`，待 G04 存储 |
| 直播观众媒体平面 | `rtc::live_viewer::UnimplementedLiveMediaPlane` | `MediaPlaneNotImplemented`，待 WebRTC/LiveKit 订阅 |
| 通话快照 SQLite 持久化 | `features/calls::snapshot::UnavailableSnapshotStore` | `NotImplemented`，当前仅内存 |
| 桥碎片注册 | `ui/src-tauri/src/core_bridge/domains/calls.inc` | 文件已建并通过桩编译，**尚未被 include/路由**（R1） |
| 前端页面挂载/来电事件订阅 | `features/calls/**` | 组件已建并通过 tsc，**尚未接入 shell 路由/core_subscribe**（W1） |

## 3. 待注册清单（交给 R1 / W1 / workspace 登记）

### 3.1 R1：dispatch 路由臂 + IMPLEMENTED_ACTIONS（`dispatch.inc` 由 R1 改，G09 不改）
1. `core_bridge.rs` 在 `dispatch.inc`（及 support 辅助函数）之后
   `include!("core_bridge/domains/calls.inc");`。
2. `route_for` 增加前缀（当前无 `rtc` 域）：
   `("rtc", _) => g09_calls_router::<R>,`
3. `call_router` 增加臂，委托 `act_g09_*`：
   - `call.invite` → `act_g09_call_invite`，params：`call_id:string, conv_id:string, callee:string, caller_device:string, callee_devices:string[], video?:bool`；data：服务端呼叫会话。
   - `call.accept` → `act_g09_call_accept`，params：`call_id, device`。
   - `call.reject` → `act_g09_call_reject`，params：`call_id, device`。
   - `call.cancel` → `act_g09_call_cancel`，params：`call_id`。
   - `call.end` → `act_g09_call_end`，params：`call_id`（幂等 hangup）。
   - `call.session.state` → `act_g09_call_session_state`，params：`call_id`；data：`{phase|state, reason, ...}`。
   - `call.records.list` → `act_g09_call_records_list`，params：`limit?:i64`；data：`{records|items: CallRecord[]}`。
   - `call.track.mute` → `act_g09_call_track_mute`，params：`call_id, kind:"audio"|"video", muted:bool`。
   - `call.track.switch` → `act_g09_call_track_switch`，params：`call_id, source_id, kind?`。
   - `call.camera` → `act_g09_call_camera`，params：`call_id, enabled:bool, source_id?`。
   - `call.track.list` → `act_g09_call_track_list`，params：`call_id`（当前桥回 NOT_IMPLEMENTED）。
   - `call.live.watch` → `act_g09_live_watch`，params：`stream_id, device, require_gesture?:bool`。
   - `call.live.leave` → `act_g09_live_leave`，params：`stream_id, device`。
   - `call.live.stop` → `act_g09_live_stop`，params：`stream_id`。
4. `video_router` 增加 `live.watch` → `act_g09_live_watch`（与 `call.live.watch` 同处理器）。
   注意 `live.stop` 旧臂已存在（D6），G09 不重复定义；R1 可选择把旧 `live.stop` 臂改指向
   `act_g09_live_stop`，或保留旧臂、前端用 `call.live.stop`。
5. `rtc.*` 经 `g09_calls_router`：
   - `rtc.device.list` → `act_g09_rtc_device_list`（当前 NOT_IMPLEMENTED）。
   - `rtc.device.select` → `act_g09_rtc_device_select`，params：`kind, device_id`。
   - `rtc.turn.credentials` → `act_g09_rtc_turn_credentials`，params：`call_id, ttl_secs?`。
   - `rtc.e2ee.status` → `act_g09_rtc_e2ee_status`（当前 NOT_IMPLEMENTED）。
   - `rtc.e2ee.key.rotate` → `act_g09_rtc_e2ee_key_rotate`，params：`call_id, epoch?`。
   - `rtc.recording.request` → `act_g09_rtc_recording_request`，params：`call_id, participants:string[], e2ee?:bool`。
   - `rtc.recording.consent` → `act_g09_rtc_recording_consent`，params：`recording_id, granted:bool`。
   - `rtc.recording.stop` → `act_g09_rtc_recording_stop`，params：`recording_id`。
6. 把上述 action_id 登记进 `IMPLEMENTED_ACTIONS` / `tests/catalog_drift.rs` 覆盖的目录，
   并补 params/data 形状（catalog_drift 会校验“每条臂可达且在册”）。
7. 锁策略：`call.*`/`rtc.*` 属业务动作，默认走 `LockPolicy::Locked`（锁定→UNAUTHENTICATED）；
   若产品要求锁定时可查通话记录/设备，由 lock-policy 所有者（非 G09）在 `contracts/lock-policy*` 调整。

### 3.2 W1：shell ACTIONS 登记（`shell/core-contract.ts` 由 W1 改，G09 不改）
前端 `features/calls/actions.ts` 已自持 id 字符串；W1 需把以下 id 加入 shell `ACTIONS`
（及必要的 params/data 类型），否则 shell 能力目录/校验可能不认：
`call.invite`、`call.accept`、`call.reject`、`call.cancel`、`call.end`、
`call.session.state`、`call.records.list`、`call.track.mute`、`call.track.switch`、
`call.camera`、`call.track.list`、`rtc.device.list`、`rtc.device.select`、
`rtc.turn.credentials`、`rtc.e2ee.status`、`rtc.e2ee.key.rotate`、
`rtc.recording.request`、`rtc.recording.consent`、`rtc.recording.stop`、
`call.live.watch`、`call.live.leave`、`call.live.stop`、`live.watch`（别名）。
另需 W1 在 shell 路由挂载 `CallWorkspace`/`CallRecordsPage`/`DevicePanel`/`LiveWatchPage`，
并把 `core_subscribe` 的来电/通话事件接到 `CallWorkspace`（当前页面由 props/手动刷新驱动）。

### 3.3 workspace member（R1 改根 `Cargo.toml`，G09 禁止改）
- 新 crate：`crates/features/calls`，包名 `wxlike-features-calls`。
- 登记后可用 `cargo check -p wxlike-features-calls`。当前因未入 workspace，仓内 `-p` 不可用，
  已用 agent 工作区 /tmp 副本 `cargo check` 验证通过（见第 4 节）。

### 3.4 G00：服务端 calls-v1 / live / device / turn / recording 路由挂载
桥碎片代理的路由（`integration-requests/G09/*.yaml` 已列）：
`POST /api/calls`、`POST /api/calls/{id}/accept|reject|cancel|hangup`、
`GET /api/calls/{id}`、`GET /api/calls/recent`、
`POST /api/calls/{id}/tracks/mute|switch`、`POST /api/devices/select`、
`POST /api/turn/credentials`、`POST /api/calls/{id}/keys/rotate`、
`POST /api/calls/{id}/recording`、`POST /api/recordings/{id}/consent|stop`、
`POST /api/live/{id}/watch|leave|stop`。未挂载前桥按 404/501 如实报错，前端不伪造成功。

## 4. 自检真实结果（仅自检，未跑 cargo test / 未跑全仓 --all-targets）

- `cargo check -p wxlike-rtc`（当时另含 `-p wxlike-sfu`；该 crate 已在 #671 归档、不再是 workspace 成员）：**exit 0**（仅既有 warning：rtc 的
  `async-trait` 未使用、根 workspace `x25519-dalek` 未使用，均非本轮引入的错误）。
- `wxlike-features-calls`：未登记 workspace member，仓内 `cargo check -p` 无法定位；
  在 agent 工作区 scratch 副本 `cargo check`（独立 manifest）：**exit 0**。
- 桥碎片 `domains/calls.inc`：用最小桩工程（模拟 `AppState/CoreState/CoreRequest/BridgeError/
  authed_json/param_*` 与 `tauri::Runtime/AppHandle`）`cargo check`：**exit 0**
  （仅桩内 dead-code warning）。R1 正式 include 后需在 `wxlike-ui` crate 再编一次。
- 前端 `cd apps/desktop-web && npx tsc --noEmit`：**exit 2**，14 个错误全部在
  **非本域、并行新增的未跟踪文件** `src/features/mini/actions.ts`（`CoreMiniPorts.core` 不存在）；
  `src/features/calls/**` **零错误**（`grep features/calls` 为空）。按任务约定只报告、不修他人文件。

## 5. 还剩的具体代码缺口

1. LiveKit sidecar 真实探活/进程管理与桌面媒体 SDK 接线（G09-01）；当前仅 adapter 与诚实错误。
2. G10/G12 原生设备枚举/采集桥，替换 `NativeDeviceBridge` 的 `BridgeUnavailable`。
3. TURN 配置到 ICE 媒体引擎的注入与 ops 凭据下发（`turn_config` 已就绪，缺宿主接线）。
4. REQ-G00-key-distribution 成员认证密钥通道，替换 `UnavailableKeyChannel`；E2EE 协商闭环。
5. 录制发起者授权服务（替换 `DenyAllRecordingAuthorizer`）与 G04 存储 sink（替换 `UnavailableRecordingSink`）。
6. 直播观众媒体平面（替换 `UnimplementedLiveMediaPlane`）与断流重连的真实订阅/重连执行。
7. `wxlike-features-calls` 的 SQLite 快照持久化适配器（当前内存实现）。
8. R1 注册桥 include/路由臂/IMPLEMENTED；W1 登记 ACTIONS 并挂载页面与来电事件订阅；
   G00 挂载服务端路由；R1 登记 workspace member。
9. 本轮按要求未执行 `cargo test`；`features/calls` 与 `rtc` 新增模块内写了 `#[cfg(test)]`
   单测（状态机/退避/门控/缺省适配器），待统一测试窗口运行。
