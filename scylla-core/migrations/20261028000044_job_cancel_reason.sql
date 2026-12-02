-- Why the server cancelled a job: queue_full for a job that it dropped from the full queue of its
-- pipeline. The server deletes such a job 24 hours after its end.
ALTER TABLE jobs ADD COLUMN cancel_reason text CHECK (cancel_reason IN ('queue_full'));

-- The jobs of a pipeline that wait for an agent, oldest first.
CREATE INDEX jobs_pipeline_pool_idx ON jobs (pipeline_id, id)
    WHERE status = 'pending' AND agent_id IS NULL;

-- The dropped jobs, for their delete.
CREATE INDEX jobs_dropped_idx ON jobs (finished_at) WHERE cancel_reason IS NOT NULL;
