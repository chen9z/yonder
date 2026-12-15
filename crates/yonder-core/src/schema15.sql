-- Version 14 to 15: what WeChat would not take until the owner writes
-- again (`ret` -2) is held, to go with their next message (ADR 0044).

CREATE TABLE held (
    id              INTEGER PRIMARY KEY,
    bot             TEXT NOT NULL,
    platform        TEXT NOT NULL CHECK (platform IN ('wechat')),
    text            TEXT NOT NULL,
    state           TEXT NOT NULL CHECK (state IN ('held', 'sending', 'sent', 'failed', 'expired')),
    error           TEXT,                      -- why failed
    held_at         TEXT NOT NULL,             -- refused at: goes once the owner writes after it
    updated_at      TEXT NOT NULL
);

CREATE INDEX idx_held_state ON held(state, bot, id);
