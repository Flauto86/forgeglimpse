\set ON_ERROR_STOP on
-- Synthetic-only rehearsal. Never run against a working database.
BEGIN;
DO $guard$
BEGIN
 IF current_database() <> 'fg_stage_d' OR current_user <> 'postgres'
    OR (SELECT array_agg(version ORDER BY version) FROM _sqlx_migrations WHERE success) IS DISTINCT FROM ARRAY(SELECT generate_series(1,16)::bigint)
    OR EXISTS(SELECT 1 FROM _sqlx_migrations WHERE NOT success)
    OR EXISTS(SELECT 1 FROM projects)
    OR EXISTS(SELECT 1 FROM scan_runs) THEN
  RAISE EXCEPTION 'Stage D fixture refuses unexpected database/schema/data';
 END IF;
END
$guard$;
INSERT INTO settings(key,value) VALUES ('setup_complete','false'),('sources','[]')
 ON CONFLICT(key) DO UPDATE SET value=excluded.value;
INSERT INTO scan_runs(run_key,started_at,finished_at,status,processed) VALUES
 ('manual-stage-d-fixture','2026-12-20T00:00:00Z','2026-12-20T00:00:02Z','partial',1);
INSERT INTO projects(canonical,name,url,first_seen,last_seen,current_data,matches,score)
VALUES ('fixture/stage-d','fixture/stage-d','https://example.invalid/repo','2026-12-20T00:00:00Z','2026-12-20T00:00:00Z',
 '{"source":"github","name":"fixture/stage-d","url":"https://example.invalid/repo","evidence":"https://example.invalid/api/repo","fetched_at":"2026-12-20T00:00:00Z","data":{"description":"synthetic stage D"}}','{}','{"total":7,"profiles":[],"profile_matches":{},"legacy_marker":"preserve"}');
INSERT INTO project_sources(project_id,source,evidence,fetched_at,raw_data)
SELECT p.id,s.source,s.evidence,'2026-12-20T00:00:00Z'::timestamptz,s.raw
FROM projects p CROSS JOIN (VALUES
 ('crates','https://example.invalid/search','{"name":"pkg-one","downloads":7}'::jsonb),
 ('npm','https://example.invalid/npm','{"name":"pkg-npm","downloads":0}'::jsonb),
 ('pypi','https://example.invalid/pypi','{"name":17}'::jsonb),
 ('crates','https://example.invalid/missing','{}'::jsonb),
 ('pypi','https://example.invalid/null','{"name":null}'::jsonb),
 ('github','https://example.invalid/api/repo','{"name":"not-a-registry-subject"}'::jsonb)
) s(source,evidence,raw) WHERE p.canonical='fixture/stage-d';
INSERT INTO project_snapshots(project_id,run_id,fetched_at,raw_data)
SELECT p.id,r.id,p.last_seen,p.current_data FROM projects p CROSS JOIN scan_runs r
WHERE p.canonical='fixture/stage-d' AND r.run_key='manual-stage-d-fixture';
INSERT INTO project_scores(project_id,run_id,scored_at,score)
SELECT p.id,r.id,p.last_seen,p.score FROM projects p CROSS JOIN scan_runs r
WHERE p.canonical='fixture/stage-d' AND r.run_key='manual-stage-d-fixture';
INSERT INTO source_errors(run_id,source,recorded_at,message)
SELECT id,'npm','2026-12-20T00:00:01Z','synthetic historical error' FROM scan_runs WHERE run_key='manual-stage-d-fixture';
INSERT INTO profile_runs(profile_id,source,checked_at)
VALUES ('rust','github','2026-12-20T00:00:00Z');
COMMIT;
