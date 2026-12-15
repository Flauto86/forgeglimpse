-- Single durable request per profile. A new key supersedes an edited profile's old work.
CREATE TABLE profile_search (
    profile_id text PRIMARY KEY REFERENCES profiles,
    run_key text NOT NULL UNIQUE,
    requested_at timestamptz NOT NULL DEFAULT now(),
    state text NOT NULL DEFAULT 'queued' CHECK (state IN ('queued','running','ok','partial','failed')),
    finished_at timestamptz,
    errors integer NOT NULL DEFAULT 0
);
