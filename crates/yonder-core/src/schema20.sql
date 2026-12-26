-- Version 19 to 20: jobs in parts (ADR 0066).

ALTER TABLE jobs ADD COLUMN whole TEXT REFERENCES jobs(id);
ALTER TABLE jobs ADD COLUMN who TEXT;
ALTER TABLE jobs ADD COLUMN parts_at TEXT;

CREATE TABLE job_after (
    job             TEXT NOT NULL REFERENCES jobs(id),
    after           TEXT NOT NULL REFERENCES jobs(id),  -- another part of the same whole
    PRIMARY KEY (job, after)
);

CREATE INDEX idx_jobs_whole ON jobs(whole) WHERE whole IS NOT NULL;
