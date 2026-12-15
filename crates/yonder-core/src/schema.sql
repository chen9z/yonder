-- The ledger, as a new one is made.

CREATE TABLE reminders (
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
    how             TEXT,                      -- its file in reminders/ (R-0006.md): how to do it, read at each firing

    CHECK (check_cmd IS NULL OR (every_spec IS NOT NULL AND check_hash IS NOT NULL))
);

CREATE TABLE deliveries (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    bot             TEXT,                      -- whose terminal; NULL: a reminder that had no bot
    reminder_id     TEXT REFERENCES reminders(id),   -- NULL: a message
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

CREATE TABLE links (
    bot             TEXT NOT NULL,
    platform        TEXT NOT NULL CHECK (platform IN ('wechat')),
    account         TEXT NOT NULL,             -- the bot's id there (iLink's)
    owner           TEXT NOT NULL,             -- who linked it: the only one it hears and answers
    base_url        TEXT NOT NULL,             -- where its calls go
    cursor          TEXT NOT NULL DEFAULT '',  -- where the next poll for messages starts
    context         TEXT,                      -- what a reply to the owner's latest message carries
    state           TEXT NOT NULL CHECK (state IN ('linked', 'revoked')),
    reason          TEXT,                      -- why revoked
    linked_at       TEXT NOT NULL,
    heard_at        TEXT,                      -- the owner's latest message
    updated_at      TEXT NOT NULL,

    PRIMARY KEY (bot, platform)
);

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

CREATE TABLE meta (
    key             TEXT PRIMARY KEY,
    value           TEXT NOT NULL
);

CREATE INDEX idx_rem_active ON reminders(state, next_fire_at);
CREATE INDEX idx_deliveries_state ON deliveries(state, bot, id);
CREATE INDEX idx_deliveries_reply ON deliveries(reply) WHERE reply IS NOT NULL;
CREATE INDEX idx_held_state ON held(state, bot, id);
