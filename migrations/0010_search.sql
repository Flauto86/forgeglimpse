-- Searchable projections stay local and follow the underlying writes in the
-- same transaction. Avoid decoding large JSON, prompts and vectors per keypress.
CREATE TABLE search_text (
    origin text NOT NULL,
    item bigint NOT NULL,
    project_id bigint NOT NULL,
    field text NOT NULL,
    body text COLLATE "C" NOT NULL,
    PRIMARY KEY (origin,item,field)
);
-- Keep long README bodies out of the heap, without decompressing on every scan.
ALTER TABLE search_text ALTER COLUMN body SET STORAGE EXTERNAL;

CREATE FUNCTION search_fold(s text) RETURNS text LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $$
    SELECT CASE WHEN lower('Я')='я' THEN lower(s)
      ELSE translate(lower(s),'АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯ','абвгдеёжзийклмнопрстуфхцчшщъыьэюя') END
$$;

CREATE FUNCTION searchable_project(p projects) RETURNS SETOF search_text
LANGUAGE sql STABLE AS $$
    SELECT 'projects',p.id,p.id,f.field,search_fold(f.body)
    FROM jsonb_to_record(CASE WHEN jsonb_typeof(p.current_data->'data')='object'
        THEN p.current_data->'data' ELSE '{}'::jsonb END) AS d(
        description text,topics jsonb,language text,license text,sources jsonb,
        readme text,dependencies jsonb,changelog text,release_notes text)
    CROSS JOIN LATERAL (VALUES
        ('name',p.name),('url',p.url),('description',d.description),
        ('topics',d.topics::text),('language',d.language),('license',d.license),
        ('source',concat_ws(' ',p.current_data->>'source',d.sources::text)),
        ('readme',d.readme),('dependencies',d.dependencies::text),
        ('release',concat_ws(' ',d.changelog,d.release_notes)),
        ('profile',(SELECT string_agg(concat_ws(' ',pid,
            p.score->'profile_matches'->pid->>'label',
            p.score->'profile_matches'->pid->>'terms'),' ') FROM unnest(p.matches) pid))
    ) AS f(field,body)
    WHERE f.body<>''
$$;

CREATE FUNCTION searchable_doc(d project_documents) RETURNS SETOF search_text
LANGUAGE sql STABLE AS $$
    SELECT 'project_documents',d.id,d.project_id,
        CASE WHEN d.kind='readme' THEN 'readme' ELSE 'document' END,
        search_fold(d.path||' '||d.body)
$$;

CREATE FUNCTION searchable_answer(a project_analyses) RETURNS SETOF search_text
LANGUAGE sql STABLE AS $$
    SELECT 'project_analyses',a.id,a.project_id,'analysis',
        search_fold(concat_ws(' ',a.result->>'inference',a.result->>'hypothesis',
            a.result->>'checks',a.result->>'unknown'))
    WHERE a.task IN ('utility','commercial') AND a.version<>'catalog/2-insufficient'
$$;

CREATE FUNCTION refresh_search_text() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP <> 'INSERT' THEN
        DELETE FROM search_text WHERE origin=TG_TABLE_NAME AND item=OLD.id;
    END IF;
    IF TG_OP <> 'DELETE' THEN
        CASE TG_TABLE_NAME
            WHEN 'projects' THEN INSERT INTO search_text SELECT * FROM searchable_project(NEW);
            WHEN 'project_documents' THEN INSERT INTO search_text SELECT * FROM searchable_doc(NEW);
            WHEN 'project_analyses' THEN INSERT INTO search_text SELECT * FROM searchable_answer(NEW);
        END CASE;
    END IF;
    RETURN NULL;
END
$$;

CREATE TRIGGER search_project_changes AFTER INSERT OR DELETE OR UPDATE OF name,url,matches,score,current_data
    ON projects FOR EACH ROW EXECUTE FUNCTION refresh_search_text();
CREATE TRIGGER search_doc_changes AFTER INSERT OR DELETE OR UPDATE ON project_documents
    FOR EACH ROW EXECUTE FUNCTION refresh_search_text();
CREATE TRIGGER search_answer_changes AFTER INSERT OR DELETE OR UPDATE ON project_analyses
    FOR EACH ROW EXECUTE FUNCTION refresh_search_text();

INSERT INTO search_text SELECT part.* FROM projects p CROSS JOIN LATERAL searchable_project(p) part;
INSERT INTO search_text SELECT part.* FROM project_documents d CROSS JOIN LATERAL searchable_doc(d) part;
INSERT INTO search_text SELECT part.* FROM project_analyses a CROSS JOIN LATERAL searchable_answer(a) part;
ANALYZE search_text;
