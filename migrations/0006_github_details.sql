-- Attempts, including failed requests, rotate independently of lightweight sightings.
-- A watch entry may not have a project yet.
CREATE TABLE github_detail_attempts (
    canonical text PRIMARY KEY,
    attempted_at timestamptz NOT NULL
);

INSERT INTO github_detail_attempts (canonical, attempted_at)
SELECT p.canonical, max(s.fetched_at)
FROM project_snapshots s JOIN projects p ON p.id = s.project_id
WHERE s.raw_data->>'source' = 'github'
  AND s.raw_data->'data'->>'head_sha' IS NOT NULL
  AND s.raw_data->'data'->>'detail_as_of' IS NULL
GROUP BY p.canonical;

-- Restore only the last observed document. Never step past a deletion or a redaction.
-- Keep historical snapshots and the current scan's SHA and timestamps untouched.
WITH latest AS (
    SELECT DISTINCT ON (s.project_id) s.project_id, s.raw_data->'data' AS d,
           s.raw_data->'fetched_at' AS observed
    FROM project_snapshots s
    WHERE s.raw_data->>'source' = 'github'
      AND s.raw_data->'data'->>'readme' IS NOT NULL
    ORDER BY s.project_id, s.fetched_at DESC, s.run_id DESC
)
UPDATE projects p
SET current_data = jsonb_set(p.current_data, '{data}', (p.current_data->'data') ||
    jsonb_strip_nulls(jsonb_build_object(
        'readme', l.d->'readme',
        'readme_cached_sha', l.d->'readme_sha',
        'readme_as_of', coalesce(l.d->'detail_as_of', l.observed),
        'readme_stale', true)))
FROM latest l
WHERE p.id = l.project_id
  AND p.current_data->'data'->>'readme' IS NULL
  AND btrim(l.d->>'readme') NOT IN ('', '[скрыто из-за возможных секретов]');
