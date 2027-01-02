#!/usr/bin/env bash
# pg_apply_root_migrations.sh —— 仓内唯一正式根 migrations/ 轨道执行器（issue #682 PR 2.1；
# Plan B Wave B1A-DDL #738/#668/#657 收拢）。
#
# 历史：Plan B 之前 DDL 分两条轨道——根目录 migrations/NNNN_*.sql（#682 PG 原生新域）
# 与 schema/proposals/Gxx 草稿（旧 scripts/pg_apply_migrations.sh，M010-M040 硬编码双跑）。
# B1A-DDL 已把 proposals 轨道全部应用过的 PG 原生 SQL 按 M 序收拢为根迁移 0010-0039，
# 本脚本随之成为唯一迁移入口：空 PostgreSQL 17 库只跑根 migrations/ 即可满足服务端
# 全部模块与 PG 测试，不再依赖 schema/proposals/ 或旧草稿脚本。
#
# 并发/重放安全（#682 / #657）：
#   1. 每个文件在【同一个 psql 会话事务】内先取 pg_advisory_xact_lock(固定键)，
#      多个执行器并发时串行化，不会并发建索引/建表；
#   2. 取锁后查 public.schema_migrations 是否已记录该 version：已记录则跳过
#      （\gset + \if 分支），未记录才执行文件并在同一事务写版本行；
#   3. 迁移文件自身全部 IF NOT EXISTS / CREATE OR REPLACE，即使绕过版本表重放也幂等；
#   4. psql -v ON_ERROR_STOP=1：任一语句失败即非零退出，连接关闭导致未提交事务整体回滚，
#      不会留下“DDL 半套 + 版本已记”的状态；
#   5. 迁移文件内【不写】BEGIN/COMMIT，事务边界由本执行器统一包裹。
#
# CI opt-in 钩子（默认/生产路径不灌测试数据、不回放断言）：
#   APPLY_FIXTURES=1  在 M017 回填迁移（0016）之前回放 pg_m017_backfill_fixture.sql
#                    （CI 专用旧侧车种子，供 M017 INSERT...SELECT 回填，对齐旧 M 序边界）；
#   APPLY_ASSERTS=1   按既定顺序回放 ci/jobs/build/pg_migration_asserts*.sql 行为断言；
#   REPLAY_IDEMPOTENT=1 在版本门控首跑后，把全部根迁移再直接重放一遍，
#                     证明 IF NOT EXISTS / CREATE OR REPLACE 在已填充库上仍幂等
#                     （继承旧草稿轨道的双跑验收语义，不删不减）。
#
# 用法：
#   DATABASE_URL=postgresql://postgres:postgres@127.0.0.1:5432/wxlike \
#     bash scripts/pg_apply_root_migrations.sh
#
# 退出码：0 = 全部迁移已应用（或此前已应用）；非 0 = 连接/迁移失败。
set -euo pipefail

: "${DATABASE_URL:?DATABASE_URL is required}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "$REPO_ROOT"

PSQL_BIN="${PSQL:-psql}"
MIGRATIONS_DIR="${REPO_ROOT}/migrations"
# 固定 advisory lock 键（bigint）。hashtext 对同一字符串稳定，跨执行器一致。
LOCK_KEY_SQL="pg_advisory_xact_lock(hashtext('wxlike_root_migrations')::bigint)"

if [[ ! -d "${MIGRATIONS_DIR}" ]]; then
  echo "pg_apply_root_migrations: ${MIGRATIONS_DIR} 不存在" >&2
  exit 1
fi

# 迁移文件清单（顺序 = 文件名词法序 = NNNN 编号序）。
shopt -s nullglob
files=("${MIGRATIONS_DIR}"/*.sql)
if [[ ${#files[@]} -eq 0 ]]; then
  echo "pg_apply_root_migrations: ${MIGRATIONS_DIR} 下没有 .sql 迁移文件" >&2
  exit 1
fi

# apply_one <file> <version> <name>
# 单会话事务：取锁 → 建版本表 → 查版本 → 未应用则执行文件 + 写版本 → COMMIT。
apply_one() {
  local file="$1" version="$2" name="$3"
  echo "=== [$(date -u +%FT%TZ)] root migration ${version} ${name} ==="
  {
    printf '%s\n' "BEGIN;"
    printf '%s\n' "SELECT ${LOCK_KEY_SQL};"
    printf '%s\n' "CREATE TABLE IF NOT EXISTS public.schema_migrations ("
    printf '%s\n' "    version    TEXT PRIMARY KEY,"
    printf '%s\n' "    name       TEXT NOT NULL,"
    printf '%s\n' "    applied_at BIGINT NOT NULL"
    printf '%s\n' ");"
    # 始终返回【一行】布尔（EXISTS），避免零行时 \gset 报 "no rows returned for \gset"
    # （psql exit 3）。\gset 把 already 置为文本 'true'/'false'，\if :already 按布尔判定：
    # 已应用 → true 走 skip；未应用 → false 走 \else 执行文件并写版本行。
    # 注意：SELECT 行尾【不能】加分号——\gset 依赖当前查询缓冲，分号会先终止并清空缓冲。
    printf '%s\n' "SELECT CASE WHEN EXISTS (SELECT 1 FROM public.schema_migrations WHERE version = '${version}') THEN 'true' ELSE 'false' END AS already"
    printf '%s\n' "\\gset"
    printf '%s\n' "\\if :already"
    printf '%s\n' "SELECT 'root migration ${version} already applied, skipping' AS note;"
    printf '%s\n' "\\else"
    cat "${file}"
    printf '%s\n' "INSERT INTO public.schema_migrations (version, name, applied_at) "
    printf '%s\n' "VALUES ('${version}', '${name}', (EXTRACT(EPOCH FROM now()) * 1000)::BIGINT) "
    printf '%s\n' "ON CONFLICT (version) DO NOTHING;"
    printf '%s\n' "\\endif"
    printf '%s\n' "COMMIT;"
  } | "${PSQL_BIN}" -X "${DATABASE_URL}" -v ON_ERROR_STOP=1 -q
}

# psql_run <sql_file> 直接回放（不经过版本表），用于幂等重跑与断言回放。
psql_run() {
  local sql_file="$1"
  echo "--- [$(date -u +%FT%TZ)] replay ${sql_file}"
  "${PSQL_BIN}" -X "${DATABASE_URL}" -v ON_ERROR_STOP=1 -q -f "${sql_file}"
}

# M017 回填 fixture 注入点：该 fixture 模拟“旧侧车数据”，必须在 M017 回填迁移
# （0016_identity_session_meta 的 INSERT ... SELECT）执行之前落库，回填才能把它
# 搬进 identity_session_meta。对齐旧 pg_apply_migrations.sh 的 M016→M017 边界顺序；
# 仅 CI 显式 APPLY_FIXTURES=1 回放，默认/生产路径绝不向任意 DATABASE_URL 灌测试假数据。
M017_BACKFILL_MIGRATION="0016_identity_session_meta"
# 首跑：版本门控逐文件应用。
for f in "${files[@]}"; do
  base="$(basename "${f}" .sql)"
  # 文件名约定 NNNN_name.sql：前 4 位为版本号，第 5 个字符必须是 '_'，其余为人读名称。
  version="${base:0:4}"
  separator="${base:4:1}"
  name="${base:5}"
  # 严格字符集：version 仅数字、name 仅 [A-Za-z0-9_]（拒绝单引号/空格/分号等），
  # 因此下方拼进 psql 的 version/name 不存在 SQL 注入面，无需再做引号转义。
  if [[ ! "${version}" =~ ^[0-9]{4}$ \
     || "${separator}" != "_" \
     || -z "${name}" \
     || ! "${name}" =~ ^[A-Za-z0-9_]+$ ]]; then
    echo "pg_apply_root_migrations: 迁移文件名必须为 NNNN_snake_name.sql（4 位数字 + 第 5 字符 '_' + name 仅 [A-Za-z0-9_]）: ${base}" >&2
    exit 1
  fi
  # M017 边界：先落旧侧车 fixture，再跑回填迁移。
  if [[ "${APPLY_FIXTURES:-0}" == "1" ]]; then
    if [[ "${base}" == "${M017_BACKFILL_MIGRATION}" ]]; then
      psql_run "ci/jobs/build/pg_m017_backfill_fixture.sql"
    fi
  fi
  apply_one "${f}" "${version}" "${name}"
done

# 幂等重跑：继承旧草稿轨道“每文件首跑 + 重跑”的验收语义。重跑不经过版本表，
# 直接把 DDL 再执行一遍，全部 IF NOT EXISTS / CREATE OR REPLACE 必须在已填充库上成立。
if [[ "${REPLAY_IDEMPOTENT:-0}" == "1" ]]; then
  for f in "${files[@]}"; do
    psql_run "${f}"
  done
fi

# 迁移断言回放：按既定顺序逐条核对表/列/索引/触发器/函数/行为；任一断言失败即非零退出。
if [[ "${APPLY_ASSERTS:-0}" == "1" ]]; then
  asserts=(
    "ci/jobs/build/pg_migration_asserts.sql"
    "ci/jobs/build/pg_migration_asserts_compat.sql"
    "ci/jobs/build/pg_migration_asserts_content.sql"
    "ci/jobs/build/pg_migration_asserts_identity_retry.sql"
    "ci/jobs/build/pg_migration_asserts_identity_session_meta.sql"
    "ci/jobs/build/pg_migration_asserts_identity_session_meta_table.sql"
    "ci/jobs/build/pg_migration_asserts_identity_session_meta_cleanup.sql"
    "ci/jobs/build/pg_migration_asserts_identity_job_open.sql"
    "ci/jobs/build/pg_migration_asserts_identity_qr_counter.sql"
    "ci/jobs/build/pg_migration_asserts_g03.sql"
    "ci/jobs/build/pg_m019_m022_behavior.sql"
    "ci/jobs/build/pg_migration_asserts_import.sql"
    "ci/jobs/build/pg_migration_asserts_import_compat.sql"
    "ci/jobs/build/pg_migration_asserts_g03_device_local.sql"
  )
  for a in "${asserts[@]}"; do
    psql_run "${a}"
  done
fi

echo "pg_apply_root_migrations: OK -> ${DATABASE_URL}"
