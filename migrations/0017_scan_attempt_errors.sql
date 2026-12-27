-- Historical errors remain available; only IDs above this floor belong to the current attempt.
ALTER TABLE scan_runs ADD COLUMN attempt_error_floor bigint NOT NULL DEFAULT 0;
-- NULL preserves legacy attribution for runs before this migration.
ALTER TABLE scan_runs ADD COLUMN attempt_started_at timestamptz;
