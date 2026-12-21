-- Separate from personal profiles, watchlist and review decisions.
CREATE TABLE radar_projects (
    project_id bigint PRIMARY KEY REFERENCES projects ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('direct','component')),
    reasons jsonb NOT NULL,
    features jsonb NOT NULL,
    first_seen timestamptz NOT NULL,
    checked_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    parent_url text,
    active boolean NOT NULL DEFAULT true,
    state jsonb NOT NULL DEFAULT '{}'
);
CREATE TABLE radar_events (
    id bigserial PRIMARY KEY,
    project_id bigint NOT NULL REFERENCES radar_projects ON DELETE CASCADE,
    at timestamptz NOT NULL,
    kind text NOT NULL,
    old_value jsonb,
    new_value jsonb NOT NULL,
    url text NOT NULL
);
CREATE INDEX radar_history ON radar_events(project_id,at DESC);
CREATE INDEX radar_recent ON radar_events(at DESC);
-- A release can recur as "latest" after a rollback or a missed scan.
CREATE UNIQUE INDEX radar_release ON radar_events(project_id,md5(new_value::text))
    WHERE kind='release';

-- Durable, coalescing inbox. Changes concurrent with a worker's transaction
-- wait for the claimed row, then enqueue a fresh pass after commit.
CREATE TABLE radar_dirty (
    project_id bigint PRIMARY KEY REFERENCES projects ON DELETE CASCADE,
    queued_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    classify boolean NOT NULL DEFAULT true
);
CREATE INDEX radar_due ON radar_dirty(queued_at,project_id);

CREATE FUNCTION radar_enqueue() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    pid bigint;
    classify_again boolean := true;
    a jsonb;
    b jsonb;
BEGIN
    IF TG_TABLE_NAME='projects' THEN
        pid := NEW.id;
        IF TG_OP='UPDATE' THEN
            a := OLD.current_data->'data';
            b := NEW.current_data->'data';
            classify_again := ROW(OLD.name,OLD.url,a->'description',a->'topics',a->'readme',a->'license')
                IS DISTINCT FROM ROW(NEW.name,NEW.url,b->'description',b->'topics',b->'readme',b->'license');
            IF NOT classify_again AND
                ROW(a->'parent',a->'archived',a->'release',a->'readme_digest',a->'stars',a->'pushed_at',
                    a->'activity_commits_7d',a->'activity_prs_7d') IS NOT DISTINCT FROM
                ROW(b->'parent',b->'archived',b->'release',b->'readme_digest',b->'stars',b->'pushed_at',
                    b->'activity_commits_7d',b->'activity_prs_7d')
            THEN RETURN NULL; END IF;
        END IF;
    ELSIF TG_TABLE_NAME='project_documents' THEN
        IF TG_OP='DELETE' THEN
            pid := OLD.project_id;
            IF NOT EXISTS (SELECT 1 FROM projects WHERE id=pid) THEN RETURN NULL; END IF;
        ELSE
            pid := NEW.project_id;
            IF NEW.kind NOT IN ('readme','guide','document','docs') THEN RETURN NULL; END IF;
            -- Re-observing the latest version changes only captured_at/blob.
            -- Reverting to an older digest must still reclassify the project.
            IF TG_OP='UPDATE' AND
               ROW(OLD.path,OLD.kind,OLD.digest) IS NOT DISTINCT FROM ROW(NEW.path,NEW.kind,NEW.digest)
               AND NOT EXISTS (SELECT 1 FROM project_documents v
                   WHERE v.project_id=pid AND v.path=NEW.path AND v.id<>NEW.id
                     AND (v.captured_at,v.id)>(least(OLD.captured_at,NEW.captured_at),NEW.id))
            THEN RETURN NULL; END IF;
        END IF;
    ELSE
        pid := NEW.project_id;
        classify_again := false;
    END IF;
    INSERT INTO radar_dirty(project_id,classify) VALUES(pid,classify_again)
        ON CONFLICT(project_id) DO UPDATE SET classify=true
        WHERE excluded.classify AND NOT radar_dirty.classify;
    RETURN NULL;
END
$$;
CREATE TRIGGER radar_project AFTER INSERT OR UPDATE OF name,url,current_data
    ON projects FOR EACH ROW EXECUTE FUNCTION radar_enqueue();
CREATE TRIGGER radar_document AFTER INSERT OR DELETE OR UPDATE
    ON project_documents FOR EACH ROW EXECUTE FUNCTION radar_enqueue();
CREATE TRIGGER radar_tag AFTER INSERT
    ON project_releases FOR EACH ROW EXECUTE FUNCTION radar_enqueue();

INSERT INTO radar_dirty(project_id) SELECT id FROM projects;
