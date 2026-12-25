-- A linked GitHub repository with no row in vcs_repository_grants waits for the proof of a person.
-- access_checked_at is the last time that a read looked for this person. access_due_at is the time
-- when the link stops if nobody gives the repository. NULL means no search, and no answer yet. A
-- grant makes the two columns without effect.
ALTER TABLE repository_links ADD COLUMN access_checked_at timestamptz;
ALTER TABLE repository_links ADD COLUMN access_due_at timestamptz;
