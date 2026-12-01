CREATE TABLE tasks (
    id              TEXT PRIMARY KEY,          -- T-0001
    title           TEXT NOT NULL,
    state           TEXT NOT NULL CHECK (state IN ('open', 'done', 'cancelled')),
    source          TEXT,                      -- such as hc:<addr>
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX idx_tasks_state ON tasks(state);
CREATE TABLE IF NOT EXISTS "reminders" (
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
    task_id         TEXT REFERENCES tasks(id),
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL, bot TEXT,

    CHECK (check_cmd IS NULL OR (every_spec IS NOT NULL AND check_hash IS NOT NULL))
);
CREATE INDEX idx_rem_active ON reminders(state, next_fire_at);
CREATE TABLE meta (
    key             TEXT PRIMARY KEY,
    value           TEXT NOT NULL
);
CREATE TABLE bot_pushes (
    bot             TEXT NOT NULL,
    target          TEXT NOT NULL,             -- local:/tmp/example/ops | gpu-box:~/bots/trainer
    agents_sha256   TEXT NOT NULL,             -- SHA-256 hex of the AGENTS.md written
    pushed_at       TEXT NOT NULL,

    PRIMARY KEY (bot, target)
);
CREATE TABLE bot_runs (
    bot             TEXT PRIMARY KEY,
    address         TEXT NOT NULL,             -- t7 | gpu-box/t7
    state           TEXT NOT NULL CHECK (state IN ('starting', 'ready', 'failed', 'gone')),
    session         TEXT,                      -- the session it was started to resume
    started_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    reason          TEXT                       -- start_timeout | needs_attention: ... | exited: ...
);
CREATE TABLE bot_sessions (
    bot             TEXT PRIMARY KEY,
    session         TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE TABLE bot_pauses (
    bot             TEXT PRIMARY KEY,
    paused_at       TEXT NOT NULL
);
CREATE TABLE handoffs (
    id              TEXT PRIMARY KEY,          -- H-0001
    bot             TEXT NOT NULL,
    body            TEXT NOT NULL,
    via             TEXT NOT NULL CHECK (via IN ('command', 'paste')),
    state           TEXT NOT NULL CHECK (state IN ('waiting', 'sending', 'delivered', 'lost')),
    created_at      TEXT NOT NULL,
    delivered_at    TEXT,
    address         TEXT,                      -- the terminal it was sent to
    sender          INTEGER,                   -- the pid sending it, while sending
    reason          TEXT                       -- why it waits or was lost
, claimed_at TEXT);
CREATE INDEX idx_handoffs_waiting ON handoffs(state, bot);
CREATE TABLE IF NOT EXISTS "deliveries" (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    bot             TEXT,                      -- whose terminal; NULL: a reminder older than version 8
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
    sent_at         TEXT, reply TEXT CHECK (reply IN ('waiting', 'answering', 'answered', 'failed', 'stopped', 'lost', 'expired')), reply_turn INTEGER, reply_error TEXT, replied_at TEXT,

    CHECK ((reminder_id IS NULL) = (trigger_kind = 'message')),
    CHECK ((message_id IS NULL) = (trigger_kind <> 'message')),
    UNIQUE (reminder_id, trigger_kind, due_at),
    UNIQUE (bot, message_id)
);
CREATE INDEX idx_deliveries_state ON deliveries(state, bot, id);
CREATE TABLE links (
    bot             TEXT PRIMARY KEY,
    platform        TEXT NOT NULL CHECK (platform IN ('wechat')),
    account         TEXT NOT NULL,             -- the bot's id there
    owner           TEXT NOT NULL,             -- who linked it: the only one it hears and answers
    base_url        TEXT NOT NULL,             -- where its calls go
    cursor          TEXT NOT NULL DEFAULT '',  -- where the next poll for messages starts
    context         TEXT,                      -- what a reply to the owner's latest message carries
    state           TEXT NOT NULL CHECK (state IN ('linked', 'revoked')),
    reason          TEXT,                      -- why revoked
    linked_at       TEXT NOT NULL,
    heard_at        TEXT,                      -- the owner's latest message
    updated_at      TEXT NOT NULL
);
CREATE INDEX idx_deliveries_reply ON deliveries(reply) WHERE reply IS NOT NULL;
