-- The program of a runner, its version and the labels that it suggests, from its hello. A runner
-- of an older version tells none. A suggested label never places a job: an admin gives it to the
-- labels of the App.
ALTER TABLE apps
    ADD COLUMN program text,
    ADD COLUMN program_version text,
    ADD COLUMN suggested_labels text[] NOT NULL DEFAULT '{}';
