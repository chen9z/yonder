-- Version 16 to 17: what came of each reminder, and what bots ask of the
-- owner (ADR 0060). A reminder delivered before has no `run`: what came of
-- it is not known.

ALTER TABLE deliveries ADD COLUMN run TEXT CHECK (run IN ('open', 'done', 'nothing', 'failed', 'silent'));
ALTER TABLE deliveries ADD COLUMN run_said TEXT;
ALTER TABLE deliveries ADD COLUMN run_file TEXT;
ALTER TABLE deliveries ADD COLUMN run_at TEXT;

CREATE TABLE asks (
    id              TEXT PRIMARY KEY,          -- Q-0001
    bot             TEXT NOT NULL,
    question        TEXT NOT NULL,
    why             TEXT,
    options         TEXT NOT NULL,             -- a JSON array of strings, the bot's pick first
    file            TEXT,
    state           TEXT NOT NULL CHECK (state IN ('open', 'answered', 'dismissed', 'withdrawn', 'expired')),
    answer          TEXT,                      -- the owner's words; why, if withdrawn
    told            INTEGER NOT NULL DEFAULT 0,  -- the owner said so in chat, as the bot tells it
    came            TEXT,                      -- what came of it after, as the bot says
    asked_at        TEXT NOT NULL,
    closed_at       TEXT,
    delivery        INTEGER REFERENCES deliveries(id)  -- what told the bot
);

CREATE INDEX idx_deliveries_run ON deliveries(run) WHERE run IS NOT NULL;
CREATE INDEX idx_asks_state ON asks(state, asked_at);
