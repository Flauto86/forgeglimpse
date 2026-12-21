-- Keep large text out of projects, snapshots and AI prompts.
CREATE TABLE project_documents (
    id bigserial PRIMARY KEY,
    project_id bigint NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    path text NOT NULL,
    kind text NOT NULL,
    quality text NOT NULL,
    body text NOT NULL CHECK (octet_length(body) BETWEEN 1 AND 524288),
    digest text NOT NULL,
    blob text,
    captured_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    UNIQUE (project_id,path,digest,quality)
);
CREATE INDEX project_document_versions ON project_documents(project_id,path,captured_at DESC);
ALTER TABLE readme_jobs ADD COLUMN expanding boolean NOT NULL DEFAULT false;

-- A blank path represents the tree itself. The previous good inventory remains
-- available until a replacement is successfully read.
CREATE TABLE library_jobs (
    project_id bigint NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    path text NOT NULL DEFAULT '',
    site text NOT NULL REFERENCES readme_hosts(site),
    kind text NOT NULL DEFAULT 'tree',
    priority integer NOT NULL,
    revision text,
    blob text,
    state text NOT NULL DEFAULT 'pending',
    due timestamptz DEFAULT now(),
    checked_at timestamptz,
    failures integer NOT NULL DEFAULT 0,
    http_status integer,
    etag text,
    inventory jsonb,
    PRIMARY KEY(project_id,path)
);
CREATE INDEX library_pending ON library_jobs(site,priority,due,project_id) WHERE due IS NOT NULL;
