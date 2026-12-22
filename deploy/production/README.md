# 生产部署

单机 Compose 形态见 `containers/server/compose.prod.yml`；镜像必须是已签名 digest，
不要用 `latest`。启动入口是 `deploy/production/up.sh`：它在调用 Docker 前检查
`WXLIKE_IMAGE` 带 `@sha256:<64 hex>`，并加载一个 0600 env 文件。直接
`docker compose up` 会绕过这道预检。

```bash
cp deploy/production/wxlike.env.example deploy/production/wxlike.env
chmod 600 deploy/production/wxlike.env
# 填入真实 digest 和密钥（含 WXLIKE_ADMIN_TOKEN / WXLIKE_ADMIN_PLATFORM_TOKEN）后：
deploy/production/up.sh
```

资源上限在 compose 中显式设置：server `2 CPU / 2 GiB`，redis `1 CPU / 512 MiB`。
生产使用受管 Redis 时不会启动 redis profile。
本文件不启动 NATS；根目录 dev compose 的 `nats-data` 卷只是本地开发用，生产若
选用 JetStream 需单独提供持久卷、快照/备份和重启演练，不能复用 dev 栈。

## 运营后台 admin（#683 起嵌入 server）

admin 不再是独立容器/镜像，而是 **server 进程内的独立回环监听器**
（`WXLIKE_ADMIN_HTTP`，默认 `127.0.0.1:8090`）：

- **仅回环**：非回环地址（`0.0.0.0`、`[::]`、局域网/公网 IP）在启动时被拒绝；
  compose 不发布 8090 端口，也**不并入**公网 `WXLIKE_HTTP` router。
- **共享平台句柄**：复用 server 组合根打开的同一个 `PlatformState`（同一库/连接
  与内存态）；admin 复用同一 `PgPool`，只读 public 平台 schema、读写独立 `admin` schema（`migrations/0002_admin_native.sql`），不再有 adminx.db。
- **访问方式**：容器内回环可达，例如
  `docker compose -f containers/server/compose.prod.yml exec server curl -fsS http://127.0.0.1:8090/health`；
  主机/运维浏览器访问请走 SSH 隧道、堡垒机或同命名空间反代，**不要**把 8090
  映射到 `0.0.0.0`。旧变量 `WXLIKE_ADMIN_BIND` 仅作兼容解析，新部署一律用
  `WXLIKE_ADMIN_HTTP` 且必须回环。
- admin 令牌（`WXLIKE_ADMIN_TOKEN`）与身份治理会话令牌
  （`WXLIKE_ADMIN_PLATFORM_TOKEN`）统一在 `wxlike.env` 注入；详见
  [`docs/adminx.md`](../../docs/adminx.md) §3。

完整发布流程见 `deploy/runbooks/release.md`。

## 上线前检查

- [ ] `deploy/production/wxlike.env` 为 0600，所有 `CHANGE_ME` 已替换；
- [ ] 镜像 digest 与 `release-manifest.json` 一致，`cosign verify` 通过；
- [ ] 监控已抓取 `/metrics`，`prometheus-alerts.yml` 已加载；
- [ ] 日志采集已接入，`check-log-redaction.py` 对样本日志通过；
- [ ] 最近一次 `restore-drill.sh` 在 7 天内，`drill.json` 记录了 RPO/RTO；
- [ ] 回滚镜像与当前版本都在 registry 中保留；
- [ ] 已知缺口清单（`ci/jobs/policy/known-gaps.json`）没有新增 release-blocking 项。

## 目录

| 文件 | 用途 |
|---|---|
| `wxlike.env.example` | 生产环境变量模板（无真实值） |
| `prometheus-alerts.yml` | 告警规则 |
| `grafana-dashboard.json` | 看板 |
| `observability.md` | 指标/日志/脱敏/缺口 |
| `backup.sh` / `restore-drill.sh` | 备份与恢复演练（实测 RPO/RTO） |
| `check-image-ref.sh` / `up.sh` | 启动前拒绝 tag/CHANGE_ME 镜像，再调用 Compose |
| `../runbooks/` | 事故、发布、回滚、备份恢复手册 |

## 未闭环的硬限制

- 数据库仍是 SQLite（G00-04 未合入 PG），单机写入；多节点共享同一 SQLite 文件
  不受支持。
- `/health` 只是存活探针；没有就绪探针（`READINESS-ENDPOINT`）。
- 日志没有统一 request id（`OBS-TRACE-ID`）。
- 移动端没有真机证据（`MOBILE-DEVICE-EVIDENCE`）：缺口仍 open，但 2026-11-05 起不再拦发布，需要时给 `make_release_manifest.py` 传 `--require-device-evidence` 恢复硬门槛。
