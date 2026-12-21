ALTER TABLE library_jobs ADD COLUMN architecture_requested boolean NOT NULL DEFAULT false;
CREATE TABLE radar_sources (
    source text PRIMARY KEY,
    cursor bigint NOT NULL DEFAULT 0,
    last_scan bigint NOT NULL DEFAULT -1,
    attempted_at timestamptz,
    success_at timestamptz,
    retry_at timestamptz,
    failures integer NOT NULL DEFAULT 0,
    problem text,
    hits integer NOT NULL DEFAULT 0,
    gap_since timestamptz,
    recovered_at timestamptz
);
CREATE TABLE radar_gaps (
    id bigserial PRIMARY KEY,
    source text NOT NULL REFERENCES radar_sources,
    term text NOT NULL,
    started_at timestamptz NOT NULL DEFAULT now(),
    recovered_at timestamptz
);
CREATE UNIQUE INDEX radar_unresolved ON radar_gaps(source) WHERE recovered_at IS NULL;

-- Freeze both observations together. Later marks or a changed profile must not
-- alter an old comparison. Never export the local profile or its matches.
CREATE TABLE radar_trials (
    id bigserial PRIMARY KEY,
    project_id bigint NOT NULL REFERENCES radar_projects ON DELETE CASCADE,
    scope text[] NOT NULL,
    days integer NOT NULL CHECK(days IN (7,30)),
    until_at timestamptz NOT NULL,
    baseline jsonb NOT NULL,
    candidate jsonb NOT NULL,
    evidence text NOT NULL,
    measured_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE(project_id,scope,days,until_at)
);
