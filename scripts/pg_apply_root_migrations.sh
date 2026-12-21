#!/usr/bin/env bash
# pg_apply_root_migrations.sh —— 仓内正式根 migrations/ 轨道执行器（issue #682 PR 2.1）。
#
# 与 schema/proposals/Gxx 草稿轨道（scripts/pg_apply_migrations.sh，M010-M030 硬编码
# 双跑幂等）并存：本脚本执行根目录 migrations/NNNN_*.sql，是 PG 原生 content/favorites
# 等新域的【正式运行时迁移】入口（禁止把运行时迁移放进 proposals 当草稿）。
#
# 并发/重放安全（#682 / #657）：
#   1. 每个文件在【同一个 psql 会话事务】内先取 pg_advisory_xact_lock(固定键)，
#      多个执行器并发时串行化，不会并发建索引/建表；
#   2. 取锁后查 public.schema_migrations 是否已记录该 version：已记录则跳过
#      （\gset + \if 分支），未记录才执行文件并在同一事务写版本行；
#   3. 迁移文件自身全部 IF NOT EXISTS / CREATE OR REPLACE，即使绕过版本表重放也幂等；
#   4. psql -v ON_ERROR_STOP=1：任一语句失败即非零退出，连接关闭导致未提交事务整体回滚，
#      不会留下“DDL 半套 + 版本已记”的状态。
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

shopt -s nullglob
files=("${MIGRATIONS_DIR}"/*.sql)
if [[ ${#files[@]} -eq 0 ]]; then
  echo "pg_apply_root_migrations: ${MIGRATIONS_DIR} 下没有 .sql 迁移文件" >&2
  exit 1
fi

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
  apply_one "${f}" "${version}" "${name}"
done

echo "pg_apply_root_migrations: OK -> ${DATABASE_URL}"
