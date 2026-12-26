# RTC 弱网与重连本地演练（2026-12-26）

对应缺口：`ci/jobs/policy/known-gaps.json` → `RTC-WEAK-NET`。

## 环境

- 真实 SFU：官方 `livekit-server 1.14.1` linux_amd64 release 二进制（未修改源码）；
- 客户端：仓库已接入的 `livekit-client@2.26.3` UMD，在 headless Chrome 146 中
  由同一页面内的 `alice` / `bob` 两个 `Room` 入房；`alice` 发布 320x240 画布视频，`bob` 订阅并用
  `RTCPeerConnection.getStats()`（经 `room.engine.pcManager.publisher`）采样 inbound-rtp；
- 链路：用户态 TCP 代理监听 `127.0.0.2:7880` → LiveKit `127.0.0.3:7880`；用户态 UDP 代理监听
  `127.0.0.2:52000` → LiveKit 媒体端口，用于注入时延/抖动/丢包与整段断网；
- TURN：LiveKit 内嵌 TURN（UDP 3478 + TLS 5349 自签证书），JoinResponse 下发短期凭据。

## 场景 A：抖动 + 丢包

- 基线 8s：jitter ≤ 0.005s，FPS 20，`packetsLost=0`；
- 弱网 16s：120ms 基准时延 ±60ms 抖动 + 8% 随机 UDP 丢包；
  - `inbound-rtp.jitter` 峰值 **0.051s**（10× 基线）；
  - `inbound-rtp.packetsLost` 从 0 增至 **19**；
  - 解码帧率从 20 FPS 最低掉到 **7 FPS**（区间 7–14）；
  - 代理计数 `udpDropped=73`；
  - 连接质量事件：`excellent → lost → poor → good`；
- 恢复 6s：jitter 回落 0，FPS 恢复 20，连接质量回到 `good`。

## 场景 B：断网 30s 重连

- 同时丢弃 UDP 52000 与 TCP 7880（媒体+信令全断）30s 后恢复，继续观察 20s；
- `a`/`b` 在约 16–17s 进入 `reconnecting`；恢复后约 16s 触发 `reconnected`；
- 随后双方都收到 `trackSubscribed`，远端视频重新挂载；
- 最终 `a=connected`、`b=connected`，FPS 恢复 20，渲染循环累计 3459 帧；
- 代理计数：`udpDropped=605`、`tcpDropped=3817` 字节、`tcpConn=7`（重连尝试）。

## 内嵌 TURN 验证

- JoinResponse 下发 `turn:127.0.0.2:3478?transport=udp` 与 `turns:127.0.0.2:443?transport=tcp`；
- 本地沙箱禁止绑定 443，演练将 `turns` URL 临时映射到 TLS 5349；使用 join 下发的每参与者短期
  凭据创建 `iceTransportPolicy: "relay"` 的独立 `RTCPeerConnection`，成功收集
  `candidate ... 127.0.0.2 30000 typ relay`，证明内嵌 TURN 认证、分配、TLS 通道均真实工作；
- 注意：loopback 别名上的 relay-only 双向 SFU 媒体未在本沙箱打穿（SFU 发往 127.0.0.2:30000 的
  STUN 检查无响应），生产公网 `coturn` / `rtc.use_external_ip` 路径仍按 `deploy/rtc/README.md`
  在部署阶段验收；这不影响本缺口要求的「真实 SFU 上记录重连/抖动/丢包证据」。

## 结论

真实 LiveKit SFU 上已记录抖动、丢包、质量降级与 30s 断网自动重连恢复的完整证据，
满足 `RTC-WEAK-NET` 的 `close_when`；摘要数据见
`docs/ops/rtc-weaknet-evidence-2026-12-26.json`。
