# M-42 / M-43：Backup、Compose 与 JetStream 运维一致性

审计基线：`60895e18`（`AUDIT-60895e18.md:695-703`）

## M-42：路径、权限、digest 与资源上限

### 修复

- **路径统一**：`deploy/runbooks/backup-restore.md` 增加路径表：
  - Linux systemd：`/var/lib/wxlike`；
  - macOS launchd：`~/Library/Application Support/wxlike`；
  - Compose：命名卷 `wxlike-data` → 容器 `/data`，不再声称存在固定
    `/srv/wxlike` 主机目录。
- **备份失败关闭**：`deploy/production/backup.sh` 在调用 `sqlite3` 前校验
  `--media`；显式传了但不存在的目录直接失败，不会静默退化成“无媒体备份”。
  不传 `--media` 才是明确的数据库单备，manifest 记录
  `media.included=false`。
- **显式权限**：脚本 `umask 077`，备份目录 `chmod 0700`，数据库/媒体包/
  manifest 全部 `chmod 0600`；不依赖调用进程的 umask。
- **镜像 digest 预检**：新增 `deploy/production/check-image-ref.sh`，只接受
  `<repository>@sha256:<64 lowercase hex>`（允许可选 tag，拒绝 `latest` 与
  `CHANGE_ME`）。新增 `deploy/production/up.sh`，加载两个 0600 env 文件、
  预检 `WXLIKE_IMAGE` / `WXLIKE_ADMIN_IMAGE` 后才调用 `docker compose up -d`。
  `deploy/production/README.md`、`rollback.md`、`docs/adminx.md` 改为走该入口。
- **资源上限**：`containers/server/compose.prod.yml` 显式设置
  server `2 CPU / 2 GiB`、adminx `1 CPU / 512 MiB`、redis `1 CPU / 512 MiB`。

### 验证

`ci/jobs/tests/test_deploy_ops.py`（`python -m unittest discover -s ci/jobs/tests`
会执行）覆盖：

- prod compose 三个服务的 `cpus` / `mem_limit` 存在；
- prod server/adminx 使用 env 镜像引用，redis 已 `@sha256`，`up.sh` 调用预检；
- 运维文档不再出现错误的固定 `/srv/wxlike` 数据路径；
- digest 预检接受合法 digest，拒绝 latest、无 digest、64 位长度错误、大写 hex
  与 `CHANGE_ME`；
- `--media` 指向不存在目录时非零退出，且错误早于 `sqlite3` 依赖；
- 有 `sqlite3` 的环境额外断言备份目录 0700、文件 0600、manifest 的
  `media.included/sha256/counts` 正确。

本机执行 `python3 -m unittest ci.jobs.tests.test_deploy_ops -v`：9 个测试中 7
个通过；2 个备份权限/manifest 用例因本机没有 `sqlite3` CLI 而跳过（CI 的
audit 作业有 sqlite3 时执行完整断言）。另外用临时 sqlite3 shim 手工跑过
`backup.sh`，确认 `0700/0600` 与 manifest 字段。

## M-43：JetStream 持久卷

### 修复

`docker-compose.yml` 的 dev NATS：

- 新增命名卷 `nats-data:/data` 与顶层 `nats-data`；
- 命令显式 `-sd /data`，确保 JetStream store 落在命名卷上，而不是容器临时层；
- `deploy/dev/README.md` 明确：这是 **dev-only** stack，生产用受管 MQ/持久化，
  不拿它冒充生产默认；`down -v` 才会删除 `nats-data`。

### 验证

- `test_deploy_ops.py::test_dev_nats_jetstream_has_a_persistent_store` 校验
  compose 的 volume、顶层卷声明、`-sd` 与 `/data`。
- 本机真实 drill（无 Docker；用 nats-server 2.10.22 文件存储验证重启语义）：
  启动 `nats-server -js -sd /tmp/wxlike-nats-store -p 14222 -m 18222`，创建
  `storage=file` 的 stream `M43` 并发布 1 条 `m43.test`；停止进程后用同一个
  `-sd` 重启，`/jsz?streams=true` 仍报告 `streams=1 / messages=1`，store
  `/tmp/wxlike-nats-store/jetstream`。这证明 JetStream 文件存储 + 重启恢复的
  语义；Compose 命名卷把同一路径持久化到 `nats-data`。

边界：本机没有 Docker daemon，未执行 `docker compose down/up` 的容器级重启
演练；compose 层由静态配置测试守住，容器级 drill 需要 Docker 主机执行。

## CI

`audit` 作业的 `python -m unittest discover -s ci/jobs/tests` 会跑完整测试；
`ci` / `security` / `audit` 三条工作流结果见批末提交记录。
