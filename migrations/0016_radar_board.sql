-- A blank feature means the decision covers the whole project.
CREATE TABLE radar_decisions (
    id bigserial PRIMARY KEY,
    project_id bigint NOT NULL REFERENCES radar_projects(project_id) ON DELETE CASCADE,
    feature text NOT NULL DEFAULT '',
    decision text NOT NULL CHECK (decision IN ('use','adapt','watch','reject')),
    reason text NOT NULL CHECK (char_length(btrim(reason)) BETWEEN 1 AND 500),
    decided_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX radar_decisions_lookup ON radar_decisions(project_id,feature,id DESC);
CREATE VIEW radar_latest AS
    SELECT DISTINCT ON (project_id,feature) *
    FROM radar_decisions ORDER BY project_id,feature,id DESC;
