-- The number of jobs of one pipeline that wait for an agent. 0: no limit.
ALTER TABLE instance_settings
    ADD COLUMN pending_jobs_limit integer NOT NULL DEFAULT 30 CHECK (pending_jobs_limit >= 0);
