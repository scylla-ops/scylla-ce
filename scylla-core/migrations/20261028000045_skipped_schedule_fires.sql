-- A fire of a schedule while a job of its trigger waits for an agent is skipped, as a delivery of
-- a webhook that does not match its conditions. The old check has no name: find it by its text.
DO $$
DECLARE
    old text;
BEGIN
    SELECT conname INTO old FROM pg_constraint
    WHERE conrelid = 'trigger_fires'::regclass AND contype = 'c'
      AND pg_get_constraintdef(oid) LIKE '%skipped%'
      AND pg_get_constraintdef(oid) LIKE '%webhook%';
    IF old IS NOT NULL THEN
        EXECUTE format('ALTER TABLE trigger_fires DROP CONSTRAINT %I', old);
    END IF;
END $$;

ALTER TABLE trigger_fires ADD CONSTRAINT trigger_fires_skipped_source
    CHECK (status <> 'skipped' OR source IN ('webhook', 'schedule'));
