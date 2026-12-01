-- Version 10 to 11: the tables of what Yonder no longer does go, and
-- reminders lose `task_id` (it pointed at one of them). Both tables are
-- copied over: deliveries point at the new reminders, which then take
-- the old name (a rename carries the reference with it).

CREATE TABLE reminders_v11 (
    id              TEXT PRIMARY KEY,          -- R-0001
    content         TEXT NOT NULL,
    state           TEXT NOT NULL CHECK (state IN ('active', 'fired', 'cancelled', 'expired')),
    next_fire_at    TEXT NOT NULL,
    every_spec      TEXT,                      -- NULL: once; else 5m | 2h | 1d | daily@09:00 | weekly:1@09:00
    snooze_until    TEXT,
    last_fired_at   TEXT,
    check_cmd       TEXT,
    check_hash      TEXT,                      -- SHA-256 hex of the trimmed stdout, never the output
    check_once      INTEGER NOT NULL DEFAULT 0 CHECK (check_once IN (0, 1)),
    check_until     TEXT,                      -- NULL: forever
    last_checked_at TEXT,
    check_failures  INTEGER NOT NULL DEFAULT 0,
    check_error     TEXT,                      -- exit:N | signal:N | timeout | output_too_large | spawn_failed: ...
    check_alerted   INTEGER NOT NULL DEFAULT 0 CHECK (check_alerted IN (0, 1)),
    bot             TEXT,                      -- whose it is; NULL: set before reminders had one
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,

    CHECK (check_cmd IS NULL OR (every_spec IS NOT NULL AND check_hash IS NOT NULL))
);
INSERT INTO reminders_v11 (id, content, state, next_fire_at, every_spec, snooze_until, last_fired_at, check_cmd, check_hash, check_once, check_until, last_checked_at, check_failures, check_error, check_alerted, bot, created_at, updated_at)
    SELECT id, content, state, next_fire_at, every_spec, snooze_until, last_fired_at, check_cmd, check_hash, check_once, check_until, last_checked_at, check_failures, check_error, check_alerted, bot, created_at, updated_at FROM reminders;

CREATE TABLE deliveries_v11 (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    bot             TEXT,                      -- whose terminal; NULL: a reminder that had no bot
    reminder_id     TEXT REFERENCES reminders_v11(id),   -- NULL: a message
    message_id      TEXT,                      -- <platform>/<its id>, for a message
    trigger_kind    TEXT NOT NULL CHECK (trigger_kind IN ('time', 'check_changed', 'check_failing', 'check_expired', 'message')),
    due_at          TEXT NOT NULL,             -- the time that went off, or the message was sent
    body            TEXT NOT NULL,             -- the envelope, as sent
    state           TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'sending', 'sent', 'lost')),
    attempts        INTEGER NOT NULL DEFAULT 0,
    last_error      TEXT,
    sent_to         TEXT,
    created_at      TEXT NOT NULL,
    sent_at         TEXT,
    reply           TEXT CHECK (reply IN ('waiting', 'answering', 'answered', 'failed', 'stopped', 'lost', 'expired')),
    reply_turn      INTEGER,                   -- the terminal's turn when the message was typed in
    reply_error     TEXT,
    replied_at      TEXT,

    CHECK ((reminder_id IS NULL) = (trigger_kind = 'message')),
    CHECK ((message_id IS NULL) = (trigger_kind <> 'message')),
    UNIQUE (reminder_id, trigger_kind, due_at),
    UNIQUE (bot, message_id)
);
INSERT INTO deliveries_v11 (id, bot, reminder_id, message_id, trigger_kind, due_at, body, state, attempts, last_error, sent_to, created_at, sent_at, reply, reply_turn, reply_error, replied_at)
    SELECT id, bot, reminder_id, message_id, trigger_kind, due_at, body, state, attempts, last_error, sent_to, created_at, sent_at, reply, reply_turn, reply_error, replied_at FROM deliveries;

DROP TABLE deliveries;
DROP TABLE reminders;
DROP TABLE tasks;
DROP TABLE bot_pushes;
DROP TABLE bot_runs;
DROP TABLE bot_sessions;
DROP TABLE bot_pauses;
DROP TABLE handoffs;
ALTER TABLE reminders_v11 RENAME TO reminders;
ALTER TABLE deliveries_v11 RENAME TO deliveries;
CREATE INDEX idx_rem_active ON reminders(state, next_fire_at);
CREATE INDEX idx_deliveries_state ON deliveries(state, bot, id);
CREATE INDEX idx_deliveries_reply ON deliveries(reply) WHERE reply IS NOT NULL;
