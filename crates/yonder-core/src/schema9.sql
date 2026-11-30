-- Version 9 (I1): a bot linked to a chat app, and what its owner says
-- there delivered to its terminal like a reminder. Deliveries say whose
-- they are (`bot`; before, only their reminder did) and may be a message
-- (`trigger_kind` 'message', no reminder, `message_id` the app's), so the
-- table is copied over. A message is written once: (bot, message_id).

CREATE TABLE deliveries_v9 (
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
    sent_at         TEXT,

    CHECK ((reminder_id IS NULL) = (trigger_kind = 'message')),
    CHECK ((message_id IS NULL) = (trigger_kind <> 'message')),
    UNIQUE (reminder_id, trigger_kind, due_at),
    UNIQUE (bot, message_id)
);
INSERT INTO deliveries_v9 (id, bot, reminder_id, trigger_kind, due_at, body, state, attempts, last_error, sent_to, created_at, sent_at)
    SELECT d.id, r.bot, d.reminder_id, d.trigger_kind, d.due_at, d.body, d.state, d.attempts, d.last_error, d.sent_to, d.created_at, d.sent_at
    FROM deliveries d LEFT JOIN reminders r ON r.id = d.reminder_id;
DROP TABLE deliveries;
ALTER TABLE deliveries_v9 RENAME TO deliveries;
CREATE INDEX idx_deliveries_state ON deliveries(state, bot, id);

-- A bot's link to a chat app: one per bot, personal WeChat only. Its
-- token is in the keychain, never here. `linked` until the app stops
-- taking the token (`revoked`) or it is unlinked (the row goes).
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
