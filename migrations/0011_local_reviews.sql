-- A newly archived README may enrich current_data without changing fetched_at.
-- A durable request is consumed by the continuous local worker, never by a cloud route.
CREATE SEQUENCE local_review_revision;
CREATE TABLE local_reviews (
    project_id bigint PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    revision bigint NOT NULL DEFAULT nextval('local_review_revision'),
    reason text NOT NULL,
    tasks text[] NOT NULL,
    requested_at timestamptz NOT NULL DEFAULT now(),
    completed_at timestamptz
);
CREATE INDEX local_reviews_pending ON local_reviews(project_id) WHERE completed_at IS NULL;
CREATE INDEX local_latest_answer ON project_analyses(project_id,task,id DESC)
    WHERE provider='ollama' AND task IN ('utility','commercial');

CREATE VIEW local_missing_parts AS
SELECT project_id,array_agg(task ORDER BY task) tasks FROM (
    SELECT DISTINCT ON (project_id,task) project_id,task,version
    FROM project_analyses WHERE provider='ollama' AND task IN ('utility','commercial')
    ORDER BY project_id,task,id DESC
) latest WHERE version='catalog/2-insufficient' GROUP BY project_id;

-- Use the same excerpt boundary as the model. Do not react to changing badges,
-- whitespace, timestamps, stars, vectors or changes outside the observed excerpt.
CREATE FUNCTION review_excerpt(s text) RETURNS text LANGUAGE sql IMMUTABLE AS $$
    SELECT trim(regexp_replace(lower(left(coalesce(s,''),1200)), '[[:space:]]+', ' ', 'g'))
$$;
CREATE FUNCTION review_usable(s text, minimum int) RETURNS boolean LANGUAGE sql IMMUTABLE AS $$
    SELECT length(coalesce(s,''))>=minimum
       AND length(regexp_replace(left(s,1200),'[[:space:][:punct:]]','','g'))>=8
       AND s NOT LIKE '[скрыто из-за возможных секретов]%'
$$;
CREATE FUNCTION review_changed(a text,b text) RETURNS boolean LANGUAGE sql IMMUTABLE AS $$
    WITH before_words AS (SELECT DISTINCT unnest(regexp_split_to_array(review_excerpt(a),'[[:space:][:punct:][:digit:]]+')) w),
         after_words AS (SELECT DISTINCT unnest(regexp_split_to_array(review_excerpt(b),'[[:space:][:punct:][:digit:]]+')) w)
    SELECT count(*) FILTER (WHERE x.w IS NULL OR y.w IS NULL)>=greatest(5,ceil(count(*)*0.20))
    FROM before_words x FULL JOIN after_words y USING(w) WHERE length(coalesce(x.w,y.w))>1
$$;

INSERT INTO local_reviews(project_id,reason,tasks)
SELECT p.id, CASE WHEN review_usable(d->>'readme',100) THEN 'readme' ELSE 'description' END, m.tasks
FROM local_missing_parts m JOIN projects p ON p.id=m.project_id
CROSS JOIN LATERAL (SELECT p.current_data->'data' d) r
WHERE review_usable(d->>'readme',100) OR review_usable(d->>'description',50);

CREATE FUNCTION request_local_review() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    a jsonb := OLD.current_data->'data';
    b jsonb := NEW.current_data->'data';
    why text;
    parts text[];
    k text;
BEGIN
    IF a IS NULL OR b IS NULL THEN RETURN NULL; END IF;
    FOREACH k IN ARRAY ARRAY['description','readme','release_notes','changelog'] LOOP
        IF (a->>k) IS NOT DISTINCT FROM (b->>k)
           OR (k='readme' AND b->>'readme_stale'='true') THEN CONTINUE; END IF;
        IF review_usable(b->>k, CASE WHEN k='readme' THEN 100 ELSE 50 END) THEN
            IF NOT coalesce(review_usable(a->>k, CASE WHEN k='readme' THEN 100 ELSE 50 END),false) THEN
                why := k;
                SELECT tasks INTO parts FROM local_missing_parts WHERE project_id=NEW.id;
                EXIT;
            ELSIF review_changed(a->>k,b->>k) THEN
                why := k || '_changed';
                EXIT;
            END IF;
        END IF;
    END LOOP;
    IF why IS NULL THEN RETURN NULL; END IF;
    INSERT INTO local_reviews(project_id,reason,tasks)
        VALUES(NEW.id,why,coalesce(parts,ARRAY['utility','commercial']))
    ON CONFLICT(project_id) DO UPDATE SET
        revision=excluded.revision,reason=excluded.reason,requested_at=excluded.requested_at,
        tasks=CASE WHEN local_reviews.completed_at IS NULL AND cardinality(local_reviews.tasks)=2
                   THEN local_reviews.tasks ELSE excluded.tasks END, completed_at=NULL;
    RETURN NULL;
END
$$;
CREATE TRIGGER review_changes AFTER UPDATE OF current_data ON projects
    FOR EACH ROW EXECUTE FUNCTION request_local_review();
