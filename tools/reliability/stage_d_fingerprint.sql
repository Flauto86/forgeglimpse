\set ON_ERROR_STOP on
-- Complete data digest for small synthetic fixtures; not sized for production.
DO $guard$
BEGIN
 IF current_database() NOT IN ('fg_stage_d','fg_stage_d_restore','fg_stage_d_rollback','fg_stage_d_clean')
 OR current_user <> 'postgres' THEN RAISE EXCEPTION 'not a stage D database'; END IF;
END
$guard$;
SELECT format('SELECT %L AS relation, count(*) AS rows, md5(coalesce(string_agg(to_jsonb(t)::text,chr(10) ORDER BY to_jsonb(t)::text),'''')) AS digest FROM %I.%I t;',
 tablename,schemaname,tablename)
FROM pg_tables WHERE schemaname='public' ORDER BY tablename
\gexec
SELECT format('SELECT %L AS seq, last_value, is_called FROM %I.%I;',sequencename,schemaname,sequencename)
FROM pg_sequences WHERE schemaname='public' ORDER BY sequencename
\gexec
