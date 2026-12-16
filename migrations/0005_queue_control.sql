-- Separate commands from the existing single-writer checkpoint.
CREATE TABLE batch_control (
    name text PRIMARY KEY,
    heartbeat timestamptz NOT NULL,
    worker_pid integer NOT NULL,
    paused boolean NOT NULL DEFAULT false,
    current_id bigint,
    current_started timestamptz,
    last_error text,
    durations double precision[] NOT NULL DEFAULT '{}',
    priority bigint[] NOT NULL DEFAULT '{}',
    retry boolean NOT NULL DEFAULT false
);
