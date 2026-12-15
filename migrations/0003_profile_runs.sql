CREATE TABLE profile_runs (
 profile_id text NOT NULL REFERENCES profiles, source text NOT NULL,
 checked_at timestamptz NOT NULL DEFAULT now(), PRIMARY KEY(profile_id,source)
);
INSERT INTO profile_runs SELECT id,'github',last_scan FROM profiles WHERE last_scan IS NOT NULL;
