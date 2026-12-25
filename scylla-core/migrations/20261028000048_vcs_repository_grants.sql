-- Who gives a GitHub connection its repositories, as GitHub answered when the person connected the
-- account. The columns of the connection hold the administrator of the account, and a grant holds a
-- person who can access one repository. The person is a GitHub id and login: no token is here.
-- NULL columns and a repository with no grant come from a connection made before this rule. A
-- grant whose access ended stays, with the time of the end in lost_at.
ALTER TABLE vcs_connections ADD COLUMN admin_person_id bigint;
ALTER TABLE vcs_connections ADD COLUMN admin_person_login text;

CREATE TABLE vcs_repository_grants (
    connection_id uuid NOT NULL REFERENCES vcs_connections (id) ON DELETE CASCADE,
    external_id text NOT NULL,
    person_id bigint NOT NULL,
    person_login text NOT NULL,
    checked_at timestamptz NOT NULL DEFAULT now(),
    lost_at timestamptz,
    PRIMARY KEY (connection_id, external_id)
);
