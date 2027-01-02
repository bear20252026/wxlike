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
| `backup.sh` / `restore-drill.sh` | 备份与恢复演练（SQLite 实测 RPO/RTO；`backup.sh` 已支持 PG 逻辑备份） |
| `pg-backup.sh` / `pg-restore-drill.sh` | PG 物理备份（`pg_basebackup`+`pg_verifybackup`）与离线恢复产物校验（需真实 PG 工具链实跑签收） |
| `pg-topology.example.json` / `check-pg-topology.sh` | 生产 PG 主从/备份窗口/保留/owner 声明式清单与只读预检（不代替生产签收） |
| `check-image-ref.sh` / `up.sh` | 启动前拒绝 tag/CHANGE_ME 镜像，再调用 Compose |
| `../runbooks/` | 事故、发布、回滚、备份恢复手册 |

## 数据库选择与健康探针

- 默认仍是 SQLite（`WXLIKE_STORAGE=sqlite`），单机写入；多节点共享同一 SQLite 文件不受支持。
- 生产目标 PostgreSQL：`WXLIKE_STORAGE=postgres` + `WXLIKE_PG_URL`。当前 `pg_stack_blockers()` 仍保留 1 条外部验证项（真实多实例部署/故障切换/回滚演练未签收），因此 PG 启动仍需显式 `WXLIKE_PG_PARTIAL_OPT_IN=1`，在演练签收前不要将其作为生产唯一数据库。
- `containers/server/compose.prod.yml` 已带 `postgres` profile（`postgres:19.0`，未 digest-pin；生产请使用已签名的受管 PG 或显式锁定 digest），并带 `wxlike-pgdata` 卷。
- 备份：`backup.sh --db ...` 仍支持 SQLite；PG 模式用 `backup.sh --pg-url-file ...`（`pg_dump --format=custom` + `pg_restore --list` 校验）；物理备份/恢复产物校验用 `pg-backup.sh` / `pg-restore-drill.sh`（需要本机安装 PG 客户端工具，脚本已通过语法检查但尚未在真实 PG 环境实跑）。
- 健康探针：`/health` 仅存活；`GET /ready` 检查数据库与 MQ hub（任一失败 503，分项 `database`/`mq`），compose healthcheck 已指向 `/ready`。
- 请求级 `trace_id`：入口接受/生成 `x-request-id`（或 `x-trace-id`）并写入日志 span、响应头 `x-request-id` 与错误信封 `trace_id`（`OBS-TRACE-ID` 已关闭）。

## PG 拓扑与 RTC/NAT 生产预检

- PG 生产拓扑用 `deploy/production/pg-topology.example.json` 填写：`topology`（`single-primary` / `primary-replica`）、主备地址、`max_connections`/池大小、UTC 备份窗口、WAL 归档目录/异地桶/加密/保留天数、RPO/RTO、ops/DBA owner 与签收 ticket。填完后运行：
  ```bash
  deploy/production/check-pg-topology.sh --manifest deploy/production/pg-topology.json
  # 割接时在真实主库上追加只读探针并归档 JSON：
  deploy/production/check-pg-topology.sh --manifest deploy/production/pg-topology.json \
    --pg-url "postgresql://..." --json-out /var/backups/wxlike/pg-topology.json
  ```
  预检只验证清单形状与 PG 只读观测（`archive_mode=on`、`wal_level=replica|logical`、主从流复制）；**不代替** DBA/ops 生产签收，输出 JSON 明确 `production_signoff: false`。
- RTC 公网 profile：
  - 在 `wxlike.env` 设置 `WXLIKE_LIVEKIT_CONFIG=../../deploy/rtc/livekit.prod.yaml`（其中 `rtc.use_external_ip: true`），`WXLIKE_LIVEKIT_URL=wss://...`，`WXLIKE_TURN_URL=turns:...:5349`。
  - 把证书放到宿主机 `deploy/rtc/certs/turn.crt|turn.key`（或设 `WXLIKE_TURN_CERT_DIR`），并设 `WXLIKE_TURN_CERT=/etc/coturn/certs/turn.crt`、`WXLIKE_TURN_KEY=/etc/coturn/certs/turn.key`；`WXLIKE_TURN_EXTERNAL_IP` 填公网 IP（1:1 NAT 可用 `PUBLIC_IP/PRIVATE_IP`）。
  - 防火墙/NAT 映射：`7880/tcp`（wss 反代）、`7881/tcp`、`50000-50100/udp`、`3478/tcp+udp`、`5349/tcp`（`turns:443 -> 5349` 由 LB 转发）、`49160-49200/udp`。
  - 启动前运行 `deploy/rtc/check-prod-rtc.sh` 检查配置与证书；它仍是配置预检，公网 `wss://`/`turns://`/NAT 连通性仍需部署签收（见 `docs/ops/rtc-weaknet-drill.md` 与 `deploy/rtc/README.md`）。

## 未闭环的硬限制

- PG 真实多实例部署/故障切换/回滚演练尚未签收（`G00-04-PG` open）；演练完成前 PG 只能 opt-in，SQLite 仍是默认。
- 移动端没有真机证据（`MOBILE-DEVICE-EVIDENCE`）：缺口仍 open，但 2026-11-05 起不再拦发布，需要时给 `make_release_manifest.py` 传 `--require-device-evidence` 恢复硬门槛。
- 真实 macOS/Windows/Android/iOS OS 钥匙串实机证据仍缺（`SECRETS-OS-BACKED` open）；桌面默认已改用 `OsSecrets`（keyring 优先 + AEAD 加密文件兜底，不再写明文 `secrets.tsv`）。
