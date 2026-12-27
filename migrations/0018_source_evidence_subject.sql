-- An API response URL can contain several distinct packages of one repo.
-- Keep every surviving legacy row and its original evidence URL.
ALTER TABLE project_sources ADD COLUMN subject text NOT NULL DEFAULT '';
UPDATE project_sources
SET subject = COALESCE(raw_data->>'name', '')
WHERE source IN ('crates', 'npm', 'pypi')
  AND jsonb_typeof(raw_data->'name') = 'string';
ALTER TABLE project_sources DROP CONSTRAINT project_sources_pkey;
ALTER TABLE project_sources ADD PRIMARY KEY(project_id, source, evidence, subject);
