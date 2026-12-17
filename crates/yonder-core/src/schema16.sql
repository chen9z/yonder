-- Version 15 to 16: reminders no longer watch a command (ADR 0045). One
-- still watching is cancelled rather than left to fire at each repeat;
-- the deliveries its checks made stay as they were.

UPDATE reminders SET state = 'cancelled', updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
    WHERE state = 'active' AND check_cmd IS NOT NULL;

CREATE TABLE reminders_16 (
    id              TEXT PRIMARY KEY,          -- R-0001
    content         TEXT NOT NULL,
    state           TEXT NOT NULL CHECK (state IN ('active', 'fired', 'cancelled', 'expired')),  -- expired: a check's, before ADR 0045
    next_fire_at    TEXT NOT NULL,
    every_spec      TEXT,                      -- NULL: once; else 5m | 2h | 1d | daily@09:00 | weekly:1@09:00
    snooze_until    TEXT,
    last_fired_at   TEXT,
    bot             TEXT,                      -- whose it is; NULL: set before reminders had one
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    how             TEXT                       -- its file in reminders/ (R-0006.md): how to do it, read at each firing
);

INSERT INTO reminders_16 (id, content, state, next_fire_at, every_spec, snooze_until, last_fired_at, bot, created_at, updated_at, how)
    SELECT id, content, state, next_fire_at, every_spec, snooze_until, last_fired_at, bot, created_at, updated_at, how FROM reminders;
DROP TABLE reminders;
ALTER TABLE reminders_16 RENAME TO reminders;

CREATE INDEX idx_rem_active ON reminders(state, next_fire_at);
