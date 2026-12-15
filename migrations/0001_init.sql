CREATE TABLE scan_runs (
 id bigserial PRIMARY KEY, run_key text UNIQUE NOT NULL, started_at timestamptz NOT NULL DEFAULT now(),
 finished_at timestamptz, status text NOT NULL DEFAULT 'running', processed int NOT NULL DEFAULT 0
);
CREATE TABLE projects (
 id bigserial PRIMARY KEY, canonical text UNIQUE NOT NULL, name text NOT NULL, url text NOT NULL,
 first_seen timestamptz NOT NULL DEFAULT now(), last_seen timestamptz NOT NULL, current_data jsonb NOT NULL,
 matches text[] NOT NULL DEFAULT '{}', score jsonb NOT NULL
);
CREATE INDEX projects_latest ON projects(last_seen DESC);
CREATE INDEX projects_profiles ON projects USING gin(matches);
CREATE TABLE project_sources (
 project_id bigint REFERENCES projects NOT NULL, source text NOT NULL, evidence text NOT NULL,
 fetched_at timestamptz NOT NULL, raw_data jsonb NOT NULL,
 PRIMARY KEY(project_id,source,evidence)
);
CREATE TABLE project_snapshots (
 project_id bigint REFERENCES projects NOT NULL, run_id bigint REFERENCES scan_runs NOT NULL,
 fetched_at timestamptz NOT NULL, raw_data jsonb NOT NULL, PRIMARY KEY(project_id,run_id)
);
CREATE INDEX snapshot_time ON project_snapshots(project_id,fetched_at DESC);
CREATE TABLE project_scores (
 project_id bigint REFERENCES projects NOT NULL, run_id bigint REFERENCES scan_runs NOT NULL,
 scored_at timestamptz NOT NULL DEFAULT now(), score jsonb NOT NULL, version int NOT NULL DEFAULT 1,
 PRIMARY KEY(project_id,run_id)
);
CREATE TABLE project_analyses (
 id bigserial PRIMARY KEY, project_id bigint REFERENCES projects NOT NULL, created_at timestamptz NOT NULL DEFAULT now(),
 task text NOT NULL, provider text NOT NULL, model text NOT NULL, version text NOT NULL, input jsonb NOT NULL, result jsonb NOT NULL,
 fingerprint text NOT NULL, UNIQUE(project_id,task,fingerprint)
);
CREATE TABLE project_releases (
 project_id bigint REFERENCES projects NOT NULL, tag text NOT NULL, released_at timestamptz, evidence text NOT NULL,
 fetched_at timestamptz NOT NULL, PRIMARY KEY(project_id,tag)
);
CREATE TABLE project_dependencies (
 project_id bigint REFERENCES projects NOT NULL, run_id bigint REFERENCES scan_runs NOT NULL, dependency jsonb NOT NULL
);
CREATE INDEX dependencies_by_run ON project_dependencies(project_id,run_id);
CREATE TABLE project_security_findings (
 project_id bigint REFERENCES projects NOT NULL, run_id bigint REFERENCES scan_runs NOT NULL, finding jsonb NOT NULL
);
CREATE INDEX findings_by_run ON project_security_findings(project_id,run_id);
CREATE TABLE profiles (id text PRIMARY KEY, settings jsonb NOT NULL, last_scan timestamptz, active boolean NOT NULL DEFAULT true);
CREATE TABLE profile_keywords(profile_id text REFERENCES profiles NOT NULL, keyword text NOT NULL, PRIMARY KEY(profile_id,keyword));
CREATE TABLE watchlist (canonical text PRIMARY KEY, added_at timestamptz NOT NULL DEFAULT now());
CREATE TABLE notifications (
 id bigserial PRIMARY KEY, event_key text NOT NULL UNIQUE, kind text NOT NULL, body text NOT NULL,
 created_at timestamptz NOT NULL DEFAULT now(), state text NOT NULL DEFAULT 'pending', sent_at timestamptz
);
CREATE TABLE clusters (
 topic text PRIMARY KEY, first_seen timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now(),
 projects bigint[] NOT NULL, previous_count int NOT NULL DEFAULT 0
);
CREATE TABLE source_errors (
 id bigserial PRIMARY KEY, run_id bigint REFERENCES scan_runs NOT NULL, source text NOT NULL,
 recorded_at timestamptz NOT NULL DEFAULT now(), message text NOT NULL
);
CREATE TABLE source_status(source text PRIMARY KEY, checked_at timestamptz NOT NULL DEFAULT now(),status text NOT NULL, count int NOT NULL);
CREATE TABLE settings (key text PRIMARY KEY, value jsonb NOT NULL);
