-- Version 18 to 19: what the owner hands over (ADR 0063).

CREATE TABLE jobs (
    id              TEXT PRIMARY KEY,          -- J-0001
    title           TEXT NOT NULL,
    said            TEXT NOT NULL,             -- the owner's words
    good            TEXT NOT NULL,             -- how it is known to be done
    brief           TEXT,                      -- what the bot that handed it out adds
    judge           TEXT NOT NULL CHECK (judge IN ('check', 'lead', 'owner')),  -- who says it is done
    command         TEXT,                      -- the check: exit 0 it is done, else not
    cwd             TEXT NOT NULL,             -- where it is done, and checked
    path            TEXT NOT NULL,             -- the PATH the check was given with
    command_was     TEXT,                      -- the check as first given, if it was changed
    lead            TEXT,                      -- the bot that sees to it; NULL: none, the owner is told
    doer            TEXT,                      -- who does it; NULL: given to nobody yet
    target          TEXT,                      -- where it is told: a bot's name, or @<terminal>; NULL: nowhere (any longer)
    ours            INTEGER NOT NULL DEFAULT 0,  -- the terminal was started for it, and ends with it
    state           TEXT NOT NULL CHECK (state IN ('open', 'checking', 'looking', 'showing', 'done', 'closed', 'dropped', 'expired')),
    ended_by        TEXT,                      -- check, lead, owner; unseen: shown for days, never looked at
    result          TEXT,                      -- what came of it, as its doer says
    file            TEXT,
    news            TEXT,                      -- the last word on how it goes
    trouble         TEXT,                      -- why its lead was told to see to it
    trouble_at      TEXT,
    stands          TEXT,                      -- how its terminal stands, unless it works; since when
    stands_since    TEXT,
    nudged          INTEGER NOT NULL DEFAULT 0,  -- told it stopped without handing in
    failed          INTEGER NOT NULL DEFAULT 0,  -- the check, times in a row
    back            INTEGER NOT NULL DEFAULT 0,  -- times it was sent back
    due_at          TEXT NOT NULL,             -- a word is due by then
    opened_at       TEXT NOT NULL,
    word_at         TEXT NOT NULL,             -- the last word on it
    moved_at        TEXT NOT NULL              -- in its state since
);

CREATE TABLE job_log (
    id              INTEGER PRIMARY KEY,
    job             TEXT NOT NULL REFERENCES jobs(id),
    at              TEXT NOT NULL,
    what            TEXT NOT NULL,             -- opened, given, said, added, handed in, passed, failed, back, done, dropped, trouble
    said            TEXT
);

CREATE INDEX idx_jobs_state ON jobs(state);
CREATE INDEX idx_job_log ON job_log(job, id);
