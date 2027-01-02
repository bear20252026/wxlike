#!/usr/bin/env bash
# G00-04 PG 生产化演练：在一个【专用空库】上按 .github/workflows/ci.yml 的
# pg-migration / pg-integration job 顺序应用 M010-M039 DDL（含 CI 中的幂等重跑）。
# M033 Offline / M034 video / M035 mini / M036 catalog / M037 history archive /
# M038 discovery / M039 message search；M039 改 M037 表，故排在 M037 之后。
# media 元数据已由基线 #716 根迁移 migrations/0003_media_native.sql 覆盖，不在本 proposals 轨道。
#
# 本脚本只连接 DATABASE_URL 指向的库，不 stop/restart 任何集群，不 drop 其它库。
# 用法：
#   DATABASE_URL=postgresql://postgres:postgres@127.0.0.1:5432/wxlike_drill \
#     bash scripts/pg_apply_migrations.sh
#
# 可选（均为 CI 专用 opt-in，默认关闭；生产/演练默认路径绝不灌测试数据）：
#   APPLY_FIXTURES=1  额外回放 ci/jobs/build/pg_m017_backfill_fixture.sql
#                     （M017 回填测试种子，向 identity_* 灌 m017_backfill 假行；
#                      仅 CI 的 pg-migration/pg-integration job 显式开启）。
#   APPLY_ASSERTS=1   额外执行 ci/jobs/build/pg_migration_asserts*.sql（CI 断言）。
#
# 退出码：0 全部成功；非 0 首个失败步骤的 psql 退出码。
set -euo pipefail

: "${DATABASE_URL:?DATABASE_URL is required}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "$REPO_ROOT"

PSQL_BIN="${PSQL:-psql}"
# 统一走 -X -v ON_ERROR_STOP=1，与 CI 一致。
psql_run() {
  local desc="$1"; shift
  echo "=== [$(date -u +%FT%TZ)] $desc ==="
  "$PSQL_BIN" -X "$DATABASE_URL" -v ON_ERROR_STOP=1 -q "$@"
}

# M010 首次 + 重跑（幂等）
psql_run "M010 G06 ledger_commerce (1/2)" -f schema/proposals/G06/0001_ledger_commerce.sql
psql_run "M010 G06 ledger_commerce (2/2)" -f schema/proposals/G06/0001_ledger_commerce.sql

# M011-M016 首次 + 重跑
# 注：M012（schema/proposals/G04/0002_media_pg_compat.sql，PG media 兼容视图草案）
# 已在 #683 退役删除：媒体统一到 wxlike-media v1（M009 SQLite 运行时 schema）。
# media 九张事务性元数据表的 PG 原生落点已由基线 #716 根迁移
# migrations/0003_media_native.sql（MediaDb::from_pool 共享池口径）覆盖；本批次不另接
# 3B-3 并行 PgMedia 仓储与 proposals G11 草案，媒体对象二进制仍落本地盘/对象存储；M012 墓碑编号永不复用。
for f in \
  schema/proposals/G02/0002_identity_pg_compat.sql \
  schema/proposals/G06/0002_ledger_wallets_backfill.sql \
  schema/proposals/G05/0003_content_pg_compat.sql \
  schema/proposals/G02/0003_identity_retry.sql \
  schema/proposals/G02/0004_identity_session_meta.sql; do
  psql_run "M011-M016 $f (1/2)" -f "$f"
  psql_run "M011-M016 $f (2/2)" -f "$f"
done

# M017 前旧侧车 fixture（CI 专用测试种子）。
# 该 SQL 会向任意 DATABASE_URL 的 identity_user/identity_session_token 灌入
# m017_backfill 假行，仅供 M017 INSERT...SELECT 回填与
# pg_migration_asserts_identity_session_meta_table.sql 验证；默认【绝不】执行，
# 只有 CI 显式 APPLY_FIXTURES=1 才回放（与 APPLY_ASSERTS 同为 opt-in）。
if [[ "${APPLY_FIXTURES:-0}" == "1" ]]; then
  psql_run "M017 pre-fixture pg_m017_backfill_fixture.sql (CI-only)" -f ci/jobs/build/pg_m017_backfill_fixture.sql
fi

# M017 首次 + 重跑
for _ in 1 2; do
  psql_run "M017 identity_session_meta ($_/2)" -f schema/proposals/G02/0005_identity_session_meta.sql
done

# M018 首次 + 重跑
for _ in 1 2; do
  psql_run "M018 session_meta_cleanup ($_/2)" -f schema/proposals/G02/0006_identity_session_meta_cleanup.sql
done

# M019-M022 首次 + 重跑
for f in \
  schema/proposals/G03/0001_message_timeline.sql \
  schema/proposals/G03/0002_message_delivery.sql \
  schema/proposals/G02/0007_relations_acs.sql \
  schema/proposals/G02/0008_identity_token_serial.sql; do
  psql_run "M019-M022 $f (1/2)" -f "$f"
  psql_run "M019-M022 $f (2/2)" -f "$f"
done

# M026 identity_job 开放作业部分唯一索引（对齐 SQLite ensure_job_open_unique）。
# 依赖 G05/0003 已建 identity_job，故放在 M019-M022 之后；先收敛历史重复再建索引，
# 首次 + 重跑均幂等。（M025 为 G00/0003_import_run_lease，依赖 M023 的 import_run，
# 统一放在下方 M023/M024 之后应用。）
for _ in 1 2; do
  psql_run "M026 identity_job_open_unique ($_/2)" -f schema/proposals/G02/0009_identity_job_open_unique.sql
done

# M027 identity_qr_create_counter 扫码建票共享限流桶（对齐 SQLite qr_rate::migrate）。
# 阶段 5：identity_mount QR HTTP 链路在 PG 下经后端无关执行器写该表（UPSERT/RETURNING）；
# CREATE TABLE/INDEX IF NOT EXISTS，首次 + 重跑均幂等。
for _ in 1 2; do
  psql_run "M027 identity_qr_create_counter ($_/2)" -f schema/proposals/G02/0010_identity_qr_create_counter_pg.sql
done

# M028 identity_sms_resend_cooldown 短信重发冷却共享表（对齐 SQLite sms_cooldown::migrate）。
# identity_mount SMS resend HTTP 链路在 PG 下经后端无关执行器 UPSERT/RETURNING 原子判定 60s 冷却；
# CREATE TABLE/INDEX IF NOT EXISTS，首次 + 重跑均幂等。
for _ in 1 2; do
  psql_run "M028 identity_sms_resend_cooldown ($_/2)" -f schema/proposals/G02/0011_identity_sms_resend_cooldown_pg.sql
done

# M029 group_members 跨节点缓存版本列 + 成员变更触发器（#636 P2）。
# groups.members_version 由 group_members INSERT/DELETE 触发器原子自增，
# 平台 cached_members 读时比对实现跨节点失效；ADD COLUMN/CREATE OR REPLACE/
# DROP TRIGGER IF EXISTS，首次 + 重跑均幂等。
for _ in 1 2; do
  psql_run "M029 group_members_version ($_/2)" -f schema/proposals/G02/0012_group_members_version_pg.sql
done

# M030 会话设备本地语义表 session_unread_flag / session_local_delete（#571 方向 2）。
# PgMessageStore::conversations LEFT JOIN 这两表读取手动未读基线与本机删除恢复窗口；
# CREATE TABLE/INDEX IF NOT EXISTS，首次 + 重跑均幂等。
for _ in 1 2; do
  psql_run "M030 message_device_local ($_/2)" -f schema/proposals/G03/0003_message_device_local.sql
done

# M031 commerce PG 对齐：补 commerce_redpackets.cover_id（#684 3B-1d）。
# M010 已发布不可改，前向 ADD COLUMN IF NOT EXISTS 对齐 SQLite schema；
# 首次 + 重跑均幂等。
for _ in 1 2; do
  psql_run "M031 commerce_pg_alignment ($_/2)" -f schema/proposals/G06/0003_commerce_pg_alignment.sql
done

# M032 多设备密钥分发 PG 物理落点（#684 3B-2a）：security_device_key /
# security_device_verify / security_rotation 三表，列名/唯一键对齐
# crates/features/security/src/device_keys.rs；外键指向 M011 identity_user。
# CREATE TABLE/INDEX IF NOT EXISTS，首次 + 重跑均幂等。
for _ in 1 2; do
  psql_run "M032 security_device_keys ($_/2)" -f schema/proposals/G02/0013_security_device_keys_pg.sql
done

# M033 离线消息队列 PG 物理落点（#684 3B-3b）：offline_message 表，
# 列/索引/外键对齐 crates/net/src/offline.rs 的 SQLite offline_inbox；
# user_id 外键指向 M011 identity_user。CREATE TABLE/INDEX IF NOT EXISTS，
# 首次 + 重跑均幂等。
for _ in 1 2; do
  psql_run "M033 offline_message ($_/2)" -f schema/proposals/G03/0004_offline_message.sql
done

# M034 视频域节点本地 video.db PG 原生落点（#684 3B-3c）：watch_events /
# video_jobs / video_owners 三表，列名/唯一键对齐 crates/video/src/db.rs；
# 对象二进制仍留本地/对象存储，不随迁移搬迁。CREATE TABLE/INDEX IF NOT EXISTS，
# 首次 + 重跑均幂等。
for _ in 1 2; do
  psql_run "M034 video_sidecar ($_/2)" -f schema/proposals/G10/0001_video_pg.sql
done

# M035 小程序控制面 PG 物理落点（#684 3B-3d）：mini_apps / mini_grants /
# mini_installs 三表，列/主键/唯一/索引/过期字段对齐 server/src/mini_mount.rs
# 的 MiniApp/MiniGrant 契约；user_id 外键指向 M011 identity_user，app_id 外键
# 指向 mini_apps。CREATE TABLE/INDEX IF NOT EXISTS，首次 + 重跑均幂等。
for _ in 1 2; do
  psql_run "M035 mini_control_plane ($_/2)" -f schema/proposals/G08/0001_mini_pg.sql
done

# M036 服务目录订单/报价/幂等 PG 物理落点（#684 3B-3e）：catalog_quotes /
# catalog_orders / catalog_idem_records 三表，列逐字段对齐
# crates/service-catalog/src/store.rs 的 FileStore JSON 文档；actor 外键指向
# M011 identity_user，state CHECK 对齐 OrderState 十态。reserve_idem 并发唯一赢
# 由 PgOrderStore 的 ON CONFLICT DO NOTHING 保证。CREATE TABLE/INDEX IF NOT EXISTS，
# 首次 + 重跑均幂等。（M033/M034/M035 由并行切片预留，不在本脚本。）
for _ in 1 2; do
  psql_run "M036 catalog_orders ($_/2)" -f schema/proposals/G07/0001_catalog_orders.sql
done

# M037 历史归档正文 PG 原生落点（#684 3B-3a）：history_archive_conversations /
# history_archive_messages 两表，列语义对齐 crates/core/src/store.rs 的
# conversations/messages；server 经 HistoryArchivePort 在 PG 后端走
# crates/message PgHistoryArchive 纯 async sqlx 仓储。M033-M036 与本片一并在本批次登记。
# CREATE TABLE/INDEX IF NOT EXISTS，首次 + 重跑均幂等。
for _ in 1 2; do
  psql_run "M037 history_archive ($_/2)" -f schema/proposals/G03/0004_history_archive_pg.sql
done

# M038 发现域持久事实 PG 物理落点（#684 3B-3f）：discovery_opt_in /
# discovery_blocklist / discovery_geo_reports / discovery_contact_cards 四表，
# 列语义对齐 crates/features/discovery/src/{geo,contact_qr}.rs；外键指向 M011
# identity_user。临时态（presence/shake/nonce/location 会话）走 Redis，不在此建表。
# CREATE TABLE/INDEX IF NOT EXISTS，首次 + 重跑均幂等。
# （M033-M037 与本片一并在本批次登记。）
for _ in 1 2; do
  psql_run "M038 discovery_facts ($_/2)" -f schema/proposals/G07/0002_discovery_facts.sql
done

# M039 全局消息搜索 PG 原生投影（#684 3B-3g）：M037 归档表增 search_text 投影列 +
# pg_trgm GIN + 可见会话复合索引；PG 模式消息搜索直接查 M037，不依赖节点本地
# Tantivy/Store。
# CREATE EXTENSION/ADD COLUMN/CREATE INDEX IF NOT EXISTS，首次 + 重跑均幂等。
for _ in 1 2; do
  psql_run "M039 message_search_projection ($_/2)" -f schema/proposals/G03/0005_message_search_pg.sql
done

# M040 hub delivery_outbox PG 落点：把节点本地 SQLite 的 delivery_outbox 搬到 PG，
# 多实例共享投递任务/已送达状态；CREATE TABLE/INDEX IF NOT EXISTS，首次 + 重跑均幂等。
for _ in 1 2; do
  psql_run "M040 hub_delivery_outbox ($_/2)" -f schema/proposals/G03/0006_hub_delivery_outbox_pg.sql
done

# M023 导入控制表 首次 + 重跑
for _ in 1 2; do
  psql_run "M023 import_control ($_/2)" -f schema/proposals/G00/0001_import_control.sql
done

# M024 全量导入兼容补齐 首次 + 重跑
for _ in 1 2; do
  psql_run "M024 import_compat_backfill ($_/2)" -f schema/proposals/G00/0002_import_compat_backfill.sql
done

# M025 导入 run 所有权租约（G00/0003_import_run_lease）：给 M023 的 import_run 补
# lease_token/lease_expires_at 与索引，供导入器原子续租、崩溃恢复与互斥认领。
# 依赖 M023 已建 import_run，故放在 M023/M024 之后；ADD COLUMN/INDEX IF NOT EXISTS，
# 首次 + 重跑均幂等（0001 新库直接带列，本文件同时自愈旧库）。
for _ in 1 2; do
  psql_run "M025 import_run_lease ($_/2)" -f schema/proposals/G00/0003_import_run_lease.sql
done

# 正式根 migrations/ 轨道（issue #682 PR 2.1）：PG 原生 content/favorites 表。
# 由 scripts/pg_apply_root_migrations.sh 用 public.schema_migrations 版本防重 +
# pg_advisory_xact_lock 串行化执行（并发/重放幂等）；与上方 M010-M039 proposals 轨道
# 并存（原生表在 content/favorites 专用 schema，避免与 M014 public compat 同名表冲突）。
# M033-M039 各域持久事实均在 public proposals 轨道（与 M032 同口径）。
bash scripts/pg_apply_root_migrations.sh

if [[ "${APPLY_ASSERTS:-0}" == "1" ]]; then
  for a in \
    ci/jobs/build/pg_migration_asserts.sql \
    ci/jobs/build/pg_migration_asserts_compat.sql \
    ci/jobs/build/pg_migration_asserts_content.sql \
    ci/jobs/build/pg_migration_asserts_identity_retry.sql \
    ci/jobs/build/pg_migration_asserts_identity_session_meta.sql \
    ci/jobs/build/pg_migration_asserts_identity_session_meta_table.sql \
    ci/jobs/build/pg_migration_asserts_identity_session_meta_cleanup.sql \
    ci/jobs/build/pg_migration_asserts_identity_job_open.sql \
    ci/jobs/build/pg_migration_asserts_identity_qr_counter.sql \
    ci/jobs/build/pg_migration_asserts_g03.sql \
    ci/jobs/build/pg_migration_asserts_g03_device_local.sql \
    ci/jobs/build/pg_m019_m022_behavior.sql \
    ci/jobs/build/pg_migration_asserts_import.sql \
    ci/jobs/build/pg_migration_asserts_import_compat.sql; do
    psql_run "ASSERT $a" -f "$a"
  done
fi

echo "pg_apply_migrations: OK -> $DATABASE_URL"
