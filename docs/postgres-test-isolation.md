# 本地 PostgreSQL 测试隔离 helper（#671 Phase 0）

本文件只提供**轻量、可复制粘贴**的本地 PG 测试隔离约定，不新增脚本抽象层。
dev compose 里的 `postgres:17-alpine` 仅用于本机开发/手工联调；CI 的真实 PG 跑测
在 `ci/jobs/pg-integration/job.yml`（GitHub Actions services，`postgres:19.0`），
二者版本与生命周期独立，**不要强行统一**。

## 1. 启动（口令必填，禁止 postgres/postgres）

`docker-compose.yml` 的 `postgres` 服务用 `${POSTGRES_PASSWORD:?…}` 强制注入口令，
未设置时 `docker compose config` / `up` 会直接失败（fail-fast，不接受写死弱口令）。

```bash
# 任选其一：当前 shell 导出，或写入不入库的 .env
export POSTGRES_PASSWORD="$(openssl rand -hex 24)"
# 可选覆盖默认用户/库（默认 wxlike / wxlike_test）
# export POSTGRES_USER=wxlike POSTGRES_DB=wxlike_test

docker compose up -d postgres
docker compose ps postgres          # healthy 后再连
```

连接串（宿主回环，仅本机可达）：

```text
postgresql://wxlike:${POSTGRES_PASSWORD}@127.0.0.1:5432/wxlike_test
```

> 端口只绑定 `127.0.0.1:5432`，不对局域网/公网暴露；容器间经 compose 内部网络访问
> `postgres:5432`。数据持久化在命名卷 `pgdata`，`docker compose down` 保留，
> `docker compose down -v` 才删除。

## 2. 方案 A：每个测试运行一个独立数据库（推荐用于迁移/DDL 测试）

用 `TEMPLATE template0` 建库，避免 `template1` 里的扩展/残留被带进测试库；
跑完 `DROP DATABASE` 即完全清理，互不污染。

```bash
RUN_ID="$(date +%s)_$$"
TEST_DB="wxlike_test_${RUN_ID}"

# 建独立库（template0 干净模板）
docker compose exec -T postgres psql -U wxlike -d postgres -v ON_ERROR_STOP=1 \
  -c "CREATE DATABASE ${TEST_DB} TEMPLATE template0;"

# 测试连接串：
# postgresql://wxlike:${POSTGRES_PASSWORD}@127.0.0.1:5432/${TEST_DB}

# 跑完清理
docker compose exec -T postgres psql -U wxlike -d postgres -v ON_ERROR_STOP=1 \
  -c "DROP DATABASE ${TEST_DB};"
```

迁移类测试（`migrations/` 下的 DDL、`pg_apply_migrations.sh` 等）优先用方案 A：
每个 run 一个全新库，能真实回放 `CREATE TABLE`/索引/约束与幂等重跑。

## 3. 方案 B：独立 schema（适合快速单元测试）

不建库，在同一个库内为每个 run 建独立 schema，配合 `search_path` 隔离；
跑完 `DROP SCHEMA ... CASCADE`。

```sql
CREATE SCHEMA test_<run_id>;
SET search_path TO test_<run_id>, public;
-- ... 测试 DDL/DML ...
DROP SCHEMA test_<run_id> CASCADE;
```

注意：若迁移/代码把对象硬编码建在 `public`（或依赖 `template1` 扩展），schema 隔离
会失效，此时改用方案 A。

## 4. 边界与约束

- 本 helper 是**文档样例**，不为老脚本叠加新抽象；需要自动化时在具体测试/CI 脚本内
  直接调用 `psql`/`CREATE DATABASE`，不要新建一层通用封装。
- 不要在 `docker-compose.yml` 或本文件写死 `postgres/postgres` 弱口令；CI 临时服务
  容器的固定口令只存在于 `ci/jobs/pg-integration/job.yml` 的 ephemeral services 配置，
  与本地 dev compose 无关。
- 本机云主机无 docker daemon，`docker compose config` 未在本环境执行；compose YAML
  已通过 `yaml.safe_load` 与 `ci/jobs/tests/test_deploy_ops.py` 静态校验，
  有 docker 的环境请补跑 `docker compose config` 与 `docker compose up -d postgres`。
