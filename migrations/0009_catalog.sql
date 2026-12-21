-- Keep filter/sort keys separate from large, compressed snapshots and reports.
-- The view is used both for the initial fill and subsequent project writes.
CREATE VIEW catalog_projection AS
SELECT p.id, p.current_data->>'source' AS source,
       p.current_data#>'{data,sources}' AS sources,
       p.current_data#>>'{data,language}' AS language,
       p.score->>'category' AS category,
       CASE WHEN jsonb_typeof(p.current_data#>'{data,stars}')='number'
            THEN (p.current_data#>>'{data,stars}')::numeric END AS stars,
       CASE WHEN jsonb_typeof(p.score->'total')='number'
            THEN (p.score->>'total')::numeric ELSE 0 END AS total,
       CASE WHEN jsonb_typeof(p.score#>'{metrics,growth_7d}')='number'
            THEN (p.score#>>'{metrics,growth_7d}')::numeric END AS growth,
       CASE WHEN jsonb_typeof(p.score#>'{points,novelty}')='number'
            THEN (p.score#>>'{points,novelty}')::numeric END AS novelty,
       CASE WHEN jsonb_typeof(p.score#>'{points,commercial}')='number'
            THEN (p.score#>>'{points,commercial}')::numeric END AS commercial
FROM projects p;

CREATE TABLE catalog_metadata AS TABLE catalog_projection;
ALTER TABLE catalog_metadata ADD PRIMARY KEY(id),
    ADD FOREIGN KEY(id) REFERENCES projects(id) ON DELETE CASCADE;

CREATE FUNCTION sync_catalog_metadata() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO catalog_metadata SELECT * FROM catalog_projection WHERE id=NEW.id
    ON CONFLICT(id) DO UPDATE SET
        source=excluded.source, sources=excluded.sources, language=excluded.language,
        category=excluded.category, stars=excluded.stars, total=excluded.total,
        growth=excluded.growth, novelty=excluded.novelty, commercial=excluded.commercial
    WHERE catalog_metadata.* IS DISTINCT FROM excluded.*;
    RETURN NULL;
END;
$$;
CREATE TRIGGER catalog_update AFTER INSERT OR UPDATE OF score,current_data ON projects
FOR EACH ROW EXECUTE FUNCTION sync_catalog_metadata();
