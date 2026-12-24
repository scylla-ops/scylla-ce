-- The sign-ups of a period by origin: the accounts created, and those with a verified email.
-- It only reads. The first row, "(all)", is the total.
--
-- Use, with dates in UTC. period_start is in the period, and period_end is not:
--   psql -v period_start=2027-01-01 -v period_end=2027-02-01 -f deploy/queries/sign-up-sources.sql
--
-- Limits:
-- - A deleted account is not in the counts, so the numbers of a past period can go down.
-- - "(not known)" also has the accounts of the command line, of an admin and of the import.
-- - "Verified" is the state now, not the state at the end of the period.
-- - The server erases an origin 14 months after the creation of the account: it is then
--   "(not known)".
BEGIN READ ONLY;
SET LOCAL TIME ZONE 'UTC';
WITH accounts AS (
    SELECT u.sign_up_source,
           EXISTS (SELECT 1 FROM user_emails e
                   WHERE e.user_id = u.id AND e.verified_at IS NOT NULL) AS verified
    FROM users u
    WHERE u.created_at >= :'period_start'::timestamptz
      AND u.created_at < :'period_end'::timestamptz
)
SELECT CASE WHEN GROUPING(sign_up_source) = 1 THEN '(all)'
            ELSE coalesce(sign_up_source, '(not known)') END AS origin,
       count(*) AS accounts_created,
       count(*) FILTER (WHERE verified) AS accounts_verified
FROM accounts
GROUP BY GROUPING SETS ((), (sign_up_source))
ORDER BY GROUPING(sign_up_source) DESC, accounts_verified DESC, origin;
COMMIT;
