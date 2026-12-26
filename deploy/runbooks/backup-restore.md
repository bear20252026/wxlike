# 备份与恢复

## 目标

| 指标 | 定义 | 当前状态 |
|---|---|---|
| RPO | 可接受丢失的时间窗 | 由备份频率决定；建议每小时 `backup.sh` |
| RTO | 从开始恢复到 `/health` 通过 | 每次 `restore-drill.sh` 实测并写入 `drill.json` |
| 保留 | 备份保留期 | 本地 14 天 + 异地 30 天（按合规要求调整） |

**没有实测的 RTO 不算数**。发布前跑一次演练，把 `drill.json` 附在发布证据里。

## 路径约定

| 部署形态 | 数据目录 | 数据库/媒体 |
|---|---|---|
| Linux systemd（`deploy/linux/install.sh`） | **`/var/lib/wxlike`** | `/var/lib/wxlike/wxlike.db`、`/var/lib/wxlike/media` |
| macOS launchd | `~/Library/Application Support/wxlike` | 同目录下的 `wxlike.db`、`media/` |
| Docker Compose（`compose.prod.yml`） | 命名卷 **`wxlike-data`**，容器内 `/data` | 容器内 `/data/wxlike.db`、`/data/media` |

Compose 的命名卷由 Docker 管理，**不存在固定的宿主机数据目录**。
备份前用 `docker volume inspect wxlike_wxlike-data` 确认 `Mountpoint`，或把卷
只读挂到备份容器；不要假设它和 systemd 的 `/var/lib/wxlike` 是同一个目录。

## 备份

```bash
deploy/production/backup.sh \
  --db /var/lib/wxlike/wxlike.db \
  --media /var/lib/wxlike/media \
  --out /var/backups/wxlike \
  --label hourly
```

脚本做：

1. `sqlite3 .backup`（在线一致快照，不是 `cp`）；
2. `PRAGMA integrity_check` 必须为 `ok`；
3. 记录 schema user_version、用户数、消息数；
4. **只有显式传 `--media` 才打包媒体**；传了但目录不存在直接失败，
   不会静默生成一个“看起来成功、实际没有媒体”的备份；
5. 写 `manifest.json`（含 `media.included`、SHA256 和字节数）；
6. 备份目录强制 `0700`，数据库/媒体包/manifest 强制 `0600`，不依赖调用方 umask。

不传 `--media` 表示明确只要数据库备份，manifest 的 `media.included=false`。

cron 示例：

```cron
17 * * * * /opt/wxlike/deploy/production/backup.sh --db /var/lib/wxlike/wxlike.db --media /var/lib/wxlike/media --out /var/backups/wxlike --label hourly >> /var/log/wxlike-backup.log 2>&1
```

Compose 形态没有 `/var/lib/wxlike`，也没有固定的宿主机数据目录：先在宿主机
定位卷（`docker volume inspect wxlike_wxlike-data`），再把卷只读挂到执行
`backup.sh` 的容器/临时容器。systemd 与 Compose 的备份产物必须写到同一个
`--out` 约定（默认 `/var/backups/wxlike`），恢复演练命令不变。

## 恢复演练（不改生产）

```bash
deploy/production/restore-drill.sh \
  --backup /var/backups/wxlike/hourly-20261024T160000Z \
  --out /tmp/wxlike-restore-drill \
  --server-bin /opt/wxlike/bin/wxlike-server
```

校验：数据库哈希与 manifest 一致、`integrity_check=ok`、用户/消息计数一致、
真实二进制能在此库上启动并通过 `/health`。输出 `drill.json`：

```json
{"rpo_seconds": 3600, "rto_ms": 4200, "server_started": true, "integrity_check": "ok"}
```

`rpo_seconds` 是“恢复开始时这份备份有多旧”，不是承诺的 RPO 上限。

## 生产恢复

1. 停止写入：`systemctl stop wxlike` / `docker stop`，确认进程退出码 0；
2. 保留现场：把当前 db 和 media 移到 `*.corrupt-<ts>`，不要覆盖；
3. 解包备份到数据目录，保持属主 `10001:10001`；
4. 启动，等待 `/health` 200；
5. 跑一次对账：`POST /api/admin/reconcile`（`x-admin-token`），要求 `ok=true`；
6. 抽样登录、历史、转账各一条；
7. 记录实际 RTO 和丢失窗口，更新事故记录。

## 注意

- 恢复后旧会话 token 仍然有效（会话在数据库里）；若怀疑泄露，用
  `POST /api/sessions/revoke-others` 或提高 session 版本（见认证代码）。
- SQLite 恢复必须是整库替换，不能把旧库的 `-wal` 文件留下。
### PostgreSQL 备份与恢复（脚本已在本机真实 PG14 实跑；生产环境签收待做）

- **逻辑备份**：`backup.sh` 支持 `--pg-url` 或 `--pg-url-file`（与 `--db` 二选一），执行
  `pg_dump --format=custom --no-owner --no-privileges` → 备份目录 `wxlike.pg.dump`，
  用 `pg_restore --list` 校验并写 manifest（`database.kind="postgres"`、sha256、bytes、
  schema_version）；只恢复数据库，媒体对象字节已在 PG 内，不再需要 `--media` 本地目录。
- **物理备份/PITR 归档**：`pg-backup.sh --pg-url-file ... --out DIR --label ... [--wal-archive DIR]`
  采集源端 `archive_mode/archive_command` 元数据 → `pg_basebackup -Fp -X stream --checkpoint=fast`
  → `pg_verifybackup` → 生成 `base.tar.gz`、可选 `wal-archive.tar.gz` 与 manifest（`kind="pg_basebackup"`）。
- **恢复演练（离线产物）**：`pg-restore-drill.sh --backup DIR --out DIR` 校验 manifest、tar 哈希/字节数、
  解包后再次 `pg_verifybackup`，输出 `drill.json`（`integrity_check="pg_verifybackup_ok"`）。
- **真实 PITR/实例恢复/切换/回滚**：见 `scripts/pg_physical_restore_drill.sh`、`scripts/pg_pitr_drill.sh`、
  `scripts/pg_failover_drill.sh`、`scripts/pg_rollback_drill.sh`、`scripts/pg_stop_write_window.sh` 与
  `docs/ops/pg-cutover-runbook.md`。2026-12-26 已在本机真实 PostgreSQL 14.25 上实跑通过：物理恢复
  （RPO 11s / RTO 2s，8 项检查全 true）、PITR（30 行校验、归档 11 段）、流复制主备切换（RTO 575ms）、
  逻辑回滚（RTO 159ms）与停写窗口；同时修复 `pg-backup.sh` manifest 布尔值 bug 与
  `pg_physical_restore_drill.sh` 的 `psql -c` 参数 bug。生产拓扑/生产备份窗口的 DBA/ops 签收仍未完成，
  在签收前不要声称已完成 PG 生产割接，PG 启动仍需 `WXLIKE_PG_PARTIAL_OPT_IN=1`。
