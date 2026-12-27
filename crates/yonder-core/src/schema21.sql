-- Version 20 to 21: reminders a worker does (ADR 0070).

ALTER TABLE reminders ADD COLUMN worker TEXT;

CREATE TABLE shifts (
    id              INTEGER PRIMARY KEY,
    reminder        TEXT NOT NULL REFERENCES reminders(id),
    worker          TEXT NOT NULL,
    task            TEXT NOT NULL,             -- what it is told, whole
    due_at          TEXT NOT NULL,             -- the time that went off
    state           TEXT NOT NULL CHECK (state IN ('due', 'open', 'done', 'nothing', 'failed')),
    at              TEXT NOT NULL,             -- in its state since
    terminal        TEXT,                      -- started for it
    live            INTEGER NOT NULL DEFAULT 0,  -- that terminal is yet to be ended
    stands          TEXT,                      -- how its terminal stands, unless it works; since when
    stands_since    TEXT,

    UNIQUE (reminder, due_at)
);

CREATE INDEX idx_shifts_state ON shifts(state);
