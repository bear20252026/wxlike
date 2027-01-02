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

## 生产配置（`livekit.prod.yaml` + TLS coturn）与签收边界

仓库提供生产配置模板与预检脚本（**配置验证，不是公网签收**）：

```bash
# wxlike.env
WXLIKE_RTC_ENGINE=livekit
WXLIKE_LIVEKIT_CONFIG=../../deploy/rtc/livekit.prod.yaml
WXLIKE_LIVEKIT_URL=wss://rtc.example.com
WXLIKE_LIVEKIT_API_KEY=...
WXLIKE_LIVEKIT_API_SECRET=...            # >= 32 字节
WXLIKE_TURN_URL=turns:rtc.example.com:5349
WXLIKE_TURN_SECRET=...
WXLIKE_TURN_EXTERNAL_IP=203.0.113.10    # 1:1 NAT 可用 PUBLIC_IP/PRIVATE_IP
WXLIKE_TURN_CERT=/etc/coturn/certs/turn.crt
WXLIKE_TURN_KEY=/etc/coturn/certs/turn.key
# 可选：宿主机证书目录，默认 deploy/rtc/certs
WXLIKE_TURN_CERT_DIR=../../deploy/rtc/certs

deploy/rtc/check-prod-rtc.sh
docker compose --env-file deploy/production/wxlike.env --profile rtc \
  -f containers/server/compose.prod.yml up -d
```

- `deploy/rtc/livekit.prod.yaml` 设置 `rtc.use_external_ip: true`；
- compose 的 coturn 在 `WXLIKE_TURN_CERT`/`WXLIKE_TURN_KEY` 都设置时追加
  `--tls-listening-port=5349 --cert --pkey --no-tlsv1 --no-tlsv1_1`，并发布
  `5349/tcp`；证书目录以只读方式挂到 `/etc/coturn/certs`；
- 公网防火墙/NAT 仍需映射 `7880/tcp`（wss 反代）、`7881/tcp`、
  `50000-50100/udp`、`3478/tcp+udp`、`5349/tcp`（`turns:443 -> 5349` 由 LB 转发）、
  `49160-49200/udp`，并把 `WXLIKE_LIVEKIT_URL` / `WXLIKE_TURN_URL` 设置为
  客户端真正可达的 `wss://` / `turns://` 地址；
- `deploy/rtc/check-prod-rtc.sh` 只检查配置与本地证书文件，不验证公网可达性；
- desktop-web 已接入 `livekit-client@2.26.3` 媒体 SDK（`livekit-stage.tsx`，入房/订阅/
  自动重连/断开）；2026-12-26 在真实 `livekit-server 1.14.1` + 浏览器 SDK 上完成弱网与
  30s 断网重连演练（见 `docs/ops/rtc-weaknet-drill.md`），`RTC-WEAK-NET` 已按证据关闭；
  Android/iOS 原生媒体订阅仍随移动壳缺口跟踪；
- 生产公网仍需按上面的端口/NAT/证书要求做一次部署签收（本地演练不覆盖公网 LB 的
  `turns:443 -> 5349` 映射）。
