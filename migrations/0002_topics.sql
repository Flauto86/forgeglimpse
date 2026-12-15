-- Keep historical topic rows. Only show groups with recent observations.
CREATE VIEW technical_topics AS
 SELECT DISTINCT id,lower(t) AS topic FROM projects
 CROSS JOIN LATERAL jsonb_array_elements_text(
 CASE WHEN jsonb_typeof(current_data->'data'->'topics')='array' THEN current_data->'data'->'topics' ELSE '[]'::jsonb END
 ) WITH ORDINALITY AS x(t,n)
 WHERE last_seen>now()-interval '30 days' AND n<=32 AND length(t) BETWEEN 2 AND 64
 AND t !~* '^(region:|license:|base_model:|dataset:|arxiv:|size_categories:|language:|url:|https?:|endpoints_compatible$|[a-z]{2}$)';

CREATE FUNCTION refresh_clusters() RETURNS void LANGUAGE sql AS $$
 WITH tags AS MATERIALIZED (SELECT * FROM technical_topics),
 combinations AS (
   SELECT id,topic FROM tags
   UNION ALL
   SELECT a.id,a.topic || ' + ' || b.topic FROM tags a
   JOIN tags b ON a.id=b.id AND a.topic<b.topic
 ), groups AS (
   SELECT topic,array_agg(DISTINCT id ORDER BY id) AS ids FROM combinations
   GROUP BY topic HAVING count(DISTINCT id)>=CASE WHEN strpos(topic,' + ')>0 THEN 3 ELSE 2 END
 )
 INSERT INTO clusters(topic,projects) SELECT topic,ids FROM groups
 ON CONFLICT(topic) DO UPDATE SET previous_count=cardinality(clusters.projects),projects=excluded.projects,updated_at=now()
$$;
SELECT refresh_clusters();
CREATE VIEW active_clusters AS SELECT * FROM clusters
 WHERE updated_at=(SELECT max(updated_at) FROM clusters) AND updated_at>now()-interval '7 days';
CREATE INDEX source_project_time ON project_sources(project_id,fetched_at DESC);
CREATE INDEX analysis_lookup ON project_analyses(project_id,task,created_at DESC);
CREATE INDEX delivery_queue ON notifications(id) WHERE state='pending';
CREATE INDEX scores_by_run ON project_scores(run_id);
CREATE INDEX snapshots_by_run ON project_snapshots(run_id);
