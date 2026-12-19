-- M030 断言：会话设备本地两表（session_unread_flag / session_local_delete）
-- 存在、列类型与 SQLite 形状一致、索引齐全，且默认值 / UPSERT 幂等 / 恢复窗口
-- 过滤行为正确。只读写 `m030_assert` 前缀的 fixture，开头与结尾都清理，可重复执行。
\set ON_ERROR_STOP on

-- 1. 表与列（名称 + 类型）存在。
DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(format('%s.%s(%s)', e.tbl, e.col, e.typ), ', ' ORDER BY e.tbl, e.col)
    INTO missing
    FROM (VALUES
        ('session_unread_flag', 'user_id', 'TEXT'),
        ('session_unread_flag', 'conv_id', 'TEXT'),
        ('session_unread_flag', 'manual_unread_seq', 'BIGINT'),
        ('session_unread_flag', 'marked_at_ms', 'BIGINT'),
        ('session_local_delete', 'user_id', 'TEXT'),
        ('session_local_delete', 'conv_id', 'TEXT'),
        ('session_local_delete', 'status', 'TEXT'),
        ('session_local_delete', 'deleted_at_ms', 'BIGINT'),
        ('session_local_delete', 'recover_until_ms', 'BIGINT'),
        ('session_local_delete', 'restored_at_ms', 'BIGINT')
    ) AS e(tbl, col, typ)
    WHERE NOT EXISTS (
        SELECT 1
        FROM information_schema.columns c
        WHERE c.table_schema = 'public'
          AND c.table_name = e.tbl
          AND c.column_name = e.col
          AND c.data_type = CASE e.typ WHEN 'TEXT' THEN 'text' WHEN 'BIGINT' THEN 'bigint' END
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M030: 缺列或类型不符: %', missing;
    END IF;
END $$;

-- 2. 主键、恢复窗口索引与 mailbox owner_id 前导索引存在。
DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name)
    INTO missing
    FROM (VALUES
        ('session_unread_flag_pkey'),
        ('session_local_delete_pkey'),
        ('idx_sld_recover'),
        ('idx_mailbox_owner_id_seq')
    ) AS wanted(name)
    WHERE to_regclass('public.' || wanted.name) IS NULL;
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M030: 缺主键/索引: %', missing;
    END IF;
END $$;

-- 3. 行为：默认值、UPSERT 幂等、恢复窗口过滤。
DELETE FROM session_unread_flag WHERE user_id = 'm030_assert_u';
DELETE FROM session_local_delete WHERE user_id = 'm030_assert_u';

-- 手动未读基线：只给 NOT NULL 时间列，manual_unread_seq 取默认 0。
INSERT INTO session_unread_flag(user_id, conv_id, marked_at_ms)
VALUES ('m030_assert_u', 'm030_assert_f', 300)
ON CONFLICT (user_id, conv_id) DO NOTHING;

-- 本机删除：只给 NOT NULL 时间列，status 取默认 'deleted'。
INSERT INTO session_local_delete(user_id, conv_id, deleted_at_ms, recover_until_ms)
VALUES ('m030_assert_u', 'm030_assert_active', 100, 2000000),
       ('m030_assert_u', 'm030_assert_expired', 100, 500)
ON CONFLICT (user_id, conv_id) DO NOTHING;

-- 重复 UPSERT 不产生第二行（复合主键幂等）。
INSERT INTO session_unread_flag(user_id, conv_id, manual_unread_seq, marked_at_ms)
VALUES ('m030_assert_u', 'm030_assert_f', 7, 301)
ON CONFLICT (user_id, conv_id) DO UPDATE
  SET manual_unread_seq = EXCLUDED.manual_unread_seq,
      marked_at_ms = EXCLUDED.marked_at_ms;

DO $$
DECLARE
    v_seq bigint;
    v_status text;
    v_active bigint;
    v_window bigint;
BEGIN
    SELECT manual_unread_seq INTO v_seq
      FROM session_unread_flag
     WHERE user_id = 'm030_assert_u' AND conv_id = 'm030_assert_f';
    IF v_seq IS DISTINCT FROM 7 THEN
        RAISE EXCEPTION 'M030: 手动未读基线 UPSERT 未生效，manual_unread_seq=%', v_seq;
    END IF;

    SELECT status INTO v_status
      FROM session_local_delete
     WHERE user_id = 'm030_assert_u' AND conv_id = 'm030_assert_active';
    IF v_status IS DISTINCT FROM 'deleted' THEN
        RAISE EXCEPTION 'M030: session_local_delete.status 默认值应为 deleted，实际 %', v_status;
    END IF;

    -- 回收站口径：status='deleted' 且 recover_until_ms > now（固定 now=1000000），
    -- 只应命中窗口内的 active 行；expired（recover=500）被排除。
    SELECT count(*) INTO v_active
      FROM session_local_delete
     WHERE user_id = 'm030_assert_u' AND status = 'deleted'
       AND recover_until_ms > 1000000;
    IF v_active <> 1 THEN
        RAISE EXCEPTION 'M030: 恢复窗口过滤应只命中 1 行，实际 %', v_active;
    END IF;

    -- 默认列表口径（与 conversations WHERE 一致）：窗口内 deleted 隐藏，
    -- 过期 deleted（recover <= now）可见。这里直接验证 OR 谓词的真假分布。
    SELECT count(*) INTO v_window
      FROM session_local_delete sd
     WHERE sd.user_id = 'm030_assert_u'
       AND (sd.status IS NULL OR sd.status <> 'deleted'
            OR sd.recover_until_ms <= 1000000);
    IF v_window <> 1 THEN
        RAISE EXCEPTION 'M030: 默认列表过滤应只放行过期墓碑 1 行，实际 %', v_window;
    END IF;
END $$;

-- 清理 fixture。
DELETE FROM session_unread_flag WHERE user_id = 'm030_assert_u';
DELETE FROM session_local_delete WHERE user_id = 'm030_assert_u';
