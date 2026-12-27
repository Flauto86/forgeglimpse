\set ON_ERROR_STOP on
-- Compare all original row attributes and sequences before/after upgrade.
-- Small synthetic fixture only; do not use string_agg on production data.
DO $guard$
BEGIN
 IF current_database() NOT IN ('fg_stage_d','fg_stage_d_restore','fg_stage_d_rollback')
 OR current_user <> 'postgres' THEN RAISE EXCEPTION 'not a stage D database'; END IF;
END
$guard$;
SELECT format('SELECT %L AS relation, count(*) AS rows, md5(coalesce(string_agg((%s)::text,chr(10) ORDER BY (%s)::text),'''')) AS digest FROM %I.%I t%s;',
 tablename,
 CASE tablename WHEN 'project_sources' THEN 'to_jsonb(t)-''subject''' WHEN 'scan_runs' THEN 'to_jsonb(t)-''attempt_error_floor''-''attempt_started_at''' ELSE 'to_jsonb(t)' END,
 CASE tablename WHEN 'project_sources' THEN 'to_jsonb(t)-''subject''' WHEN 'scan_runs' THEN 'to_jsonb(t)-''attempt_error_floor''-''attempt_started_at''' ELSE 'to_jsonb(t)' END,
 schemaname,tablename,CASE tablename WHEN '_sqlx_migrations' THEN ' WHERE version<=16' ELSE '' END)
FROM pg_tables WHERE schemaname='public' ORDER BY tablename
\gexec
SELECT format('SELECT %L AS seq, last_value, is_called FROM %I.%I;',sequencename,schemaname,sequencename)
FROM pg_sequences WHERE schemaname='public' ORDER BY sequencename
\gexec
