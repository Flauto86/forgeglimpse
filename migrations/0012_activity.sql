-- Counter-only observations do not rewrite the project, reset AI work or send alerts.
CREATE TABLE github_activity_samples (
    project_id bigint NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    fetched_at timestamptz NOT NULL,
    stars bigint,
    commits_7d bigint,
    prs_7d bigint,
    commits_30d bigint,
    prs_30d bigint,
    PRIMARY KEY(project_id, fetched_at)
);
CREATE INDEX github_activity_time ON github_activity_samples(fetched_at);

-- Repository eligibility is derived from the live catalogue. Only the next
-- due date and the result of each actual attempt need a durable checkpoint.
CREATE TABLE github_activity_jobs (
    project_id bigint PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    attempted_at timestamptz NOT NULL,
    due timestamptz NOT NULL,
    status text NOT NULL
);
CREATE TABLE github_activity_clock (
    singleton boolean PRIMARY KEY DEFAULT true CHECK(singleton),
    turn bigint NOT NULL DEFAULT 0,
    next_at timestamptz NOT NULL DEFAULT now(),
    state text NOT NULL DEFAULT 'ready',
    remaining bigint,
    reset_at timestamptz
);
INSERT INTO github_activity_clock DEFAULT VALUES;
INSERT INTO readme_hosts(site) VALUES('api.github.com') ON CONFLICT DO NOTHING;

CREATE VIEW github_activity_queue AS
SELECT p.id, substring(p.canonical from 20) AS repo,
    coalesce(j.due,p.first_seen) AS due, j.attempted_at,
    w.canonical IS NOT NULL AS watched, cardinality(p.matches)>0 AS matched, m.total
FROM projects p JOIN catalog_metadata m ON m.id=p.id
LEFT JOIN github_activity_jobs j ON j.project_id=p.id
LEFT JOIN watchlist w USING(canonical)
WHERE p.canonical LIKE 'https://github.com/%'
  AND (m.source='github' OR m.sources ? 'github');

-- A full normal detail scan counts towards today's work, even after upgrade.
INSERT INTO github_activity_jobs(project_id,attempted_at,due,status)
SELECT project_id,max(fetched_at),max(fetched_at)+interval '24 hours','detail'
FROM project_snapshots
WHERE raw_data->>'source'='github' AND fetched_at>=now()-interval '24 hours'
    AND raw_data#>>'{data,activity_commits_30d}' IS NOT NULL
    AND raw_data#>>'{data,activity_prs_30d}' IS NOT NULL
GROUP BY project_id;

CREATE FUNCTION github_detail_measured() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO github_activity_jobs(project_id,attempted_at,due,status)
    VALUES(NEW.project_id,NEW.fetched_at,NEW.fetched_at+interval '24 hours','detail')
    ON CONFLICT(project_id) DO UPDATE SET attempted_at=excluded.attempted_at,due=excluded.due,status='detail'
    WHERE github_activity_jobs.attempted_at < excluded.attempted_at;
    RETURN NULL;
END
$$;
CREATE TRIGGER github_detail_measured AFTER INSERT ON project_snapshots
FOR EACH ROW WHEN (NEW.raw_data->>'source'='github'
    AND NEW.raw_data#>>'{data,activity_commits_30d}' IS NOT NULL
    AND NEW.raw_data#>>'{data,activity_prs_30d}' IS NOT NULL)
EXECUTE FUNCTION github_detail_measured();
