-- M-08：g14_journal 与 g14_audit 一样是只增不改的补账分录。
-- 0001 只建了 no-update trigger；DELETE 仍然能把分录整行抹掉，补账链就断了。
CREATE TRIGGER IF NOT EXISTS g14_journal_no_delete
BEFORE DELETE ON g14_journal
BEGIN
    SELECT RAISE(ABORT, 'g14_journal is append-only');
END;

PRAGMA user_version = 3;
