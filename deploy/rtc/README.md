# 通话媒体面 sidecar（LiveKit SFU + coturn）

服务端引擎闸与 token 签发已在 `crates/platform/src/domain/call.rs` 落地：

- `WXLIKE_RTC_ENGINE` 未设置时默认 `str0m` 兼容画像；
- 设为 `livekit` 时必须同时设置 `WXLIKE_LIVEKIT_URL`（ws/wss）、
  `WXLIKE_LIVEKIT_API_KEY`、`WXLIKE_LIVEKIT_API_SECRET`（≥32 字节），缺任一项
  `Platform` 构造阶段 fail-closed；未知引擎值也拒绝启动；
- 客户端经 `POST /api/call/{conv}/livekit-token`（桌面 `call.livekit_token` /
  FFI `call_livekit_token` / Android `WxlikeCore.callLivekitToken`）取 token；
- TURN 短期凭据仍由 `GET /api/turn/credentials`（需登录）按
  `WXLIKE_TURN_URL` + `WXLIKE_TURN_SECRET` 签发。

## 本地/自托管 compose

```bash
export WXLIKE_RTC_ENGINE=livekit
export WXLIKE_LIVEKIT_URL=ws://livekit:7880
export WXLIKE_LIVEKIT_API_KEY=devkey
export WXLIKE_LIVEKIT_API_SECRET=devsecret_devsecret_devsecret_32bytes
export WXLIKE_TURN_URL=turn:127.0.0.1:3478
export WXLIKE_TURN_SECRET=devturnsecret
docker compose --profile rtc up -d
```

compose 中的 `livekit` 读取 `deploy/rtc/livekit.yaml`（凭据由
`LIVEKIT_KEYS` 注入，不落在配置文件）；`coturn` 使用同一
`WXLIKE_TURN_SECRET` 作为 `static-auth-secret`。

## 生产签收边界（未完成）

- 真实公网 NAT 部署需设置 `rtc.use_external_ip: true`、映射
  7881/tcp、50000-50100/udp、3478/udp、49160-49200/udp，并让
  `WXLIKE_LIVEKIT_URL` 是客户端可达的 wss:// 地址；
- 客户端媒体 SDK（桌面/Android/iOS）订阅与重连尚未接入，弱网
  reconnect/jitter/loss 证据需在带许可的 TURN/SFU 环境采集，因此
  `RTC-WEAK-NET` 仍保持 open。
