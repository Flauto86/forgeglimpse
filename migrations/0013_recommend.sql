-- The empty scope is the combined feed. Freeze only IDs and rank, never old
-- reports. A saved day still reflects the latest measurements and reviews.
CREATE TABLE recommendation_days (
    day date NOT NULL,
    scope text NOT NULL,
    position smallint NOT NULL CHECK (position BETWEEN 1 AND 10),
    project_id bigint NOT NULL REFERENCES projects ON DELETE CASCADE,
    PRIMARY KEY (scope,day,position),
    UNIQUE (scope,day,project_id)
);
CREATE INDEX recommendation_exposure ON recommendation_days (project_id,day DESC);

-- Marks belong to the local owner and apply across profiles. NULL undoes a mark.
CREATE TABLE recommendation_events (
    id bigserial PRIMARY KEY,
    project_id bigint NOT NULL REFERENCES projects ON DELETE CASCADE,
    mark text CHECK (mark IN ('interesting','later','using','skip')),
    changed_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX recommendation_recent ON recommendation_events(project_id,id DESC);
CREATE VIEW recommendation_latest AS
    SELECT DISTINCT ON (project_id) project_id,mark,changed_at,id
    FROM recommendation_events ORDER BY project_id,id DESC;
