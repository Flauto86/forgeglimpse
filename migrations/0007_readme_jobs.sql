-- Explicit, finite catalogue backfills. No requests are scheduled by migration.
CREATE TABLE readme_hosts (
    site text PRIMARY KEY,
    available_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE readme_jobs (
    project_id bigint PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    site text NOT NULL REFERENCES readme_hosts,
    priority smallint NOT NULL,
    state text NOT NULL DEFAULT 'pending',
    due timestamptz DEFAULT now(),
    checked_at timestamptz,
    failures integer NOT NULL DEFAULT 0,
    http_status integer,
    variant integer NOT NULL DEFAULT 0,
    validator_url text,
    etag text,
    modified text,
    blob text,
    digest text,
    excerpt text,
    revision text
);
CREATE INDEX readme_pending ON readme_jobs(site, priority, due, project_id) WHERE due IS NOT NULL;
