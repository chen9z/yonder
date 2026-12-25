-- Version 17 to 18: what bots wait for (ADR 0062).

CREATE TABLE waits (
    id              TEXT PRIMARY KEY,          -- W-0001
    bot             TEXT NOT NULL,
    what            TEXT NOT NULL,             -- what it waits for, in words
    then_do         TEXT NOT NULL,             -- what it is to do once it came
    command         TEXT NOT NULL,             -- tells whether it has: exit 0 it has, 1 not yet, else it can't tell
    cwd             TEXT NOT NULL,
    path            TEXT NOT NULL,             -- the PATH it was set with
    every           INTEGER NOT NULL,          -- seconds between looks
    state           TEXT NOT NULL CHECK (state IN ('open', 'came', 'expired', 'unclear', 'cancelled')),
    set_at          TEXT NOT NULL,
    until           TEXT NOT NULL,             -- waited for no longer than this
    next_at         TEXT NOT NULL,             -- the next look
    looked_at       TEXT NOT NULL,
    said            TEXT NOT NULL,             -- what the last look printed
    unclear         INTEGER NOT NULL DEFAULT 0,  -- the looks in a row that could not tell
    unclear_since   TEXT,
    closed_at       TEXT,
    delivery        INTEGER REFERENCES deliveries(id)  -- what woke the bot
);

CREATE INDEX idx_waits_state ON waits(state, next_at);
