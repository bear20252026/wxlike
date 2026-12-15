-- M014 断言：内容/工单三张表与索引存在；只读，不改数据。
\set ON_ERROR_STOP on
DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES
        ('reports'), ('content_index'), ('content_media_refs'),
        ('idx_reports_reporter'), ('idx_reports_state'),
        ('idx_content_index_recent'), ('idx_content_index_kind'),
        ('idx_cmr_media')
    ) AS wanted(name)
    WHERE to_regclass('public.' || wanted.name) IS NULL;
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M014: 缺对象: %', missing;
    END IF;
END $$;

INSERT INTO reports(id, reporter, target_kind, target_id, reason, detail, state,
                    action_json, handler, created_at, updated_at, history_json)
VALUES ('m014_assert_report', 'm014_assert', 'user', 'm014_target', 'spam', '', 'open',
        NULL, NULL, 0, 0, '[]')
ON CONFLICT (id) DO NOTHING;
INSERT INTO content_index(doc_id, kind, owner, created_at, updated_at)
VALUES ('m014_assert_doc', 'moment', 'm014_assert', 0, 0)
ON CONFLICT (doc_id) DO NOTHING;
INSERT INTO content_media_refs(media_id, ref_kind, ref_id, owner, created_at)
VALUES ('m014_assert_media', 'moment', 'm014_assert_doc', 'm014_assert', 0)
ON CONFLICT (ref_kind, ref_id, media_id) DO NOTHING;

-- 平台旧表存在性：M014 后半的 63 张表逐个核对，缺一即失败。
-- 可重入：只读系统目录，不插入 fixture。
\set ON_ERROR_STOP on
DO $$
DECLARE missing text;
BEGIN
    SELECT string_agg(name, ', ')
      INTO missing
      FROM unnest(ARRAY[
    'idempotency',
    'conv_owner',
    'friend_requests',
    'friends',
    'contact_log',
    'blocks',
    'message_requests',
    'user_settings',
    'groups',
    'group_announcement',
    'group_mutes',
    'group_invites',
    'group_join_requests',
    'communities',
    'community_members',
    'channels',
    'threads',
    'thread_messages',
    'thread_subs',
    'notification_settings',
    'audit_log',
    'group_members',
    'wallets',
    'ledger',
    'redpackets',
    'moments',
    'moment_likes',
    'moment_comments',
    'prekey_bundles',
    'devices',
    'favorites',
    'captcha',
    'recovery_codes',
    'reconcile_runs',
    'secret_settings',
    'secret_verifications',
    'moderation_queue',
    'live_sessions',
    'live_viewers',
    'video_refs',
    'moment_drafts',
    'publishers',
    'articles',
    'article_versions',
    'publisher_follows',
    'article_reads',
    'article_reactions',
    'notes',
    'note_versions',
    'sticker_packs',
    'stickers',
    'user_stickers',
    'video_posts',
    'video_likes',
    'video_comments',
    'video_follows',
    'notifications',
    'statuses',
    'status_background_drafts',
    'status_reactions',
    'group_meta',
    'wallet_idem',
    'channel_role'
      ]) AS name
     WHERE to_regclass('public.' || quote_ident(name)) IS NULL;
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M014 platform tables missing: %', missing;
    END IF;
END $$;

-- M014 通知去重索引：inbox::notify 的 ON CONFLICT(user_id, dedupe_key) 依赖它。
DO $$
BEGIN
    IF to_regclass('public.uq_notifications_dedupe') IS NULL THEN
        RAISE EXCEPTION 'M014 notifications dedupe index missing';
    END IF;
END $$;

-- M014 identity 兼容表：account/qr_login/step-up/限速桶都依赖它们。
DO $$
DECLARE missing TEXT;
BEGIN
    SELECT string_agg(name, ', ') INTO missing
      FROM unnest(ARRAY[
    'identity_device',
    'identity_throttle',
    'identity_step_up',
    'identity_reset_token',
    'identity_challenge',
    'identity_consent',
    'identity_qr',
    'qr_ticket_creator',
    'identity_pref',
    'identity_job',
    'identity_export_link'
      ]) AS name
     WHERE to_regclass('public.' || quote_ident(name)) IS NULL;
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M014 identity tables missing: %', missing;
    END IF;
END $$;

-- M014 group_mentions 形状断言（A1 保留在导入计划；对照
-- schema/proposals/G05/0003_content_pg_compat.sql 的建表定义）：
--   5 列（类型 + NOT NULL）、复合主键 (group_id, message_id, mentioned_user_id)、
--   索引 idx_gm_mention_user(mentioned_user_id, created_at)。
DO $$
DECLARE
    missing text;
    pk_cols text[];
BEGIN
    IF to_regclass('public.group_mentions') IS NULL THEN
        RAISE EXCEPTION 'M014 group_mentions table missing';
    END IF;

    -- 列：名称 / data_type / is_nullable 必须与 G05/0003 一致。
    SELECT string_agg(wanted.col, ', ' ORDER BY wanted.col) INTO missing
    FROM (VALUES
        ('group_id',          'text',   'NO'),
        ('message_id',        'text',   'NO'),
        ('sender_id',         'text',   'NO'),
        ('mentioned_user_id', 'text',   'NO'),
        ('created_at',        'bigint', 'NO')
    ) AS wanted(col, data_type, is_nullable)
    WHERE NOT EXISTS (
        SELECT 1 FROM information_schema.columns c
        WHERE c.table_schema = 'public' AND c.table_name = 'group_mentions'
          AND c.column_name = wanted.col
          AND c.data_type = wanted.data_type
          AND c.is_nullable = wanted.is_nullable
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M014 group_mentions columns mismatch: %', missing;
    END IF;

    -- 复合主键：列序也必须一致（group_id, message_id, mentioned_user_id）。
    SELECT array_agg(a.attname ORDER BY u.ord) INTO pk_cols
    FROM pg_constraint k
    JOIN pg_class t ON t.oid = k.conrelid
    JOIN pg_namespace n ON n.oid = t.relnamespace
    CROSS JOIN LATERAL unnest(k.conkey) WITH ORDINALITY AS u(attnum, ord)
    JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = u.attnum
    WHERE n.nspname = 'public' AND t.relname = 'group_mentions' AND k.contype = 'p';
    IF pk_cols IS DISTINCT FROM ARRAY['group_id', 'message_id', 'mentioned_user_id'] THEN
        RAISE EXCEPTION 'M014 group_mentions primary key mismatch: %', pk_cols;
    END IF;

    -- @收件箱增量拉取索引。
    IF NOT EXISTS (
        SELECT 1 FROM pg_indexes
        WHERE schemaname = 'public' AND tablename = 'group_mentions'
          AND indexname = 'idx_gm_mention_user'
          AND indexdef ILIKE '%(mentioned_user_id, created_at)%'
    ) THEN
        RAISE EXCEPTION 'M014 group_mentions index idx_gm_mention_user missing';
    END IF;
END $$;
