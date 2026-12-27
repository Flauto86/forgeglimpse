\set ON_ERROR_STOP on
-- Only the synthetic upgraded DB. Both migration and compatibility checks are assertions.
BEGIN;
DO $check$
DECLARE p bigint;
BEGIN
 IF current_database() <> 'fg_stage_d' OR current_user <> 'postgres'
 OR (SELECT array_agg(version ORDER BY version) FROM _sqlx_migrations WHERE success) IS DISTINCT FROM ARRAY(SELECT generate_series(1,18)::bigint)
 OR EXISTS(SELECT 1 FROM _sqlx_migrations WHERE NOT success) THEN RAISE EXCEPTION 'unexpected target or ledger'; END IF;
 IF (SELECT pg_get_constraintdef(oid) FROM pg_constraint WHERE conrelid='project_sources'::regclass AND contype='p') IS DISTINCT FROM 'PRIMARY KEY (project_id, source, evidence, subject)' THEN RAISE EXCEPTION 'wrong primary key'; END IF;
 SELECT id INTO STRICT p FROM projects WHERE canonical='fixture/stage-d';
 IF (SELECT count(*) FROM project_sources) <> 6
 OR (SELECT count(*) FROM project_sources WHERE source='crates' AND subject='pkg-one' AND evidence='https://example.invalid/search' AND raw_data->>'downloads'='7') <> 1
 OR (SELECT count(*) FROM project_sources WHERE source='npm' AND subject='pkg-npm' AND raw_data->>'downloads'='0') <> 1
 OR (SELECT count(*) FROM project_sources WHERE source IN ('crates','pypi','github') AND subject='') <> 4
 OR (SELECT count(*) FROM scan_runs WHERE run_key='manual-stage-d-fixture' AND attempt_error_floor=0 AND attempt_started_at IS NULL AND status='partial' AND processed=1) <> 1
 OR (SELECT count(*) FROM source_errors WHERE message='synthetic historical error') <> 1
 OR (SELECT count(*) FROM project_snapshots WHERE project_id=p) <> 1
 OR (SELECT count(*) FROM project_scores WHERE project_id=p AND score->>'legacy_marker'='preserve' AND score->>'total'='7') <> 1
 OR (SELECT count(*) FROM profile_runs WHERE profile_id='rust' AND source='github' AND checked_at='2026-12-20T00:00:00Z') <> 1 THEN RAISE EXCEPTION 'legacy data not conserved'; END IF;
 RAISE NOTICE 'Legacy rows, subject backfill, NULL/zero and old score preserved';
 BEGIN
   INSERT INTO project_sources VALUES(p,'crates','https://example.invalid/search','2026-12-21T00:00:00Z','{"name":"pkg-one","downloads":8}')
   ON CONFLICT(project_id,source,evidence) DO UPDATE SET fetched_at=excluded.fetched_at,raw_data=excluded.raw_data;
   RAISE EXCEPTION 'old writer unexpectedly succeeded';
 EXCEPTION WHEN invalid_column_reference THEN
   RAISE NOTICE 'Confirmed old writer rejected, SQLSTATE %', SQLSTATE;
 END;
 INSERT INTO project_sources(project_id,source,evidence,fetched_at,raw_data,subject)
 VALUES(p,'crates','https://example.invalid/search','2026-12-21T00:00:00Z','{"name":"pkg-two","downloads":12}','pkg-two')
 ON CONFLICT(project_id,source,evidence,subject) DO UPDATE SET fetched_at=excluded.fetched_at,raw_data=excluded.raw_data
 WHERE project_sources.fetched_at<excluded.fetched_at;
 IF (SELECT count(*) FROM project_sources WHERE project_id=p AND source='crates' AND evidence='https://example.invalid/search') <> 2 THEN RAISE EXCEPTION 'shared evidence package identity lost'; END IF;
 RAISE NOTICE 'New writer keeps two distinct packages';
END
$check$;
ROLLBACK;
