-- The ledger, as a new one is made.

CREATE TABLE reminders (
    id              TEXT PRIMARY KEY,          -- R-0001
    content         TEXT NOT NULL,
    state           TEXT NOT NULL CHECK (state IN ('active', 'fired', 'cancelled', 'expired')),  -- expired: a check's, before ADR 0062
    next_fire_at    TEXT NOT NULL,
    every_spec      TEXT,                      -- NULL: once; else 5m | 2h | 1d | daily@09:00 | weekly:1@09:00
    snooze_until    TEXT,
    last_fired_at   TEXT,
    bot             TEXT,                      -- whose it is; NULL: set before reminders had one
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    how             TEXT,                      -- its file in reminders/ (R-0006.md) saying how to do it; read at each firing
    worker          TEXT                       -- who does it; started anew each time; NULL: its bot
);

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
    nudged          INTEGER NOT NULL DEFAULT 0,  -- times it was told that it stopped without a word

    UNIQUE (reminder, due_at)
);

CREATE TABLE deliveries (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    bot             TEXT,                      -- whose terminal; NULL: a reminder that had no bot
    reminder_id     TEXT REFERENCES reminders(id),   -- NULL: a message
    message_id      TEXT,                      -- <platform>/<its id>, for a message
    trigger_kind    TEXT NOT NULL CHECK (trigger_kind IN ('time', 'check_changed', 'check_failing', 'check_expired', 'message')),  -- check_*: before ADR 0062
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
    run             TEXT CHECK (run IN ('open', 'done', 'nothing', 'failed', 'silent')),  -- what came of a reminder, or of what was waited for; NULL: neither, not sent, or from before ADR 0060
    run_said        TEXT,                      -- in its bot's words
    run_file        TEXT,
    run_at          TEXT,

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
    moved_at        TEXT NOT NULL,             -- in its state since
    whole           TEXT REFERENCES jobs(id),  -- the job it is a part of
    who             TEXT,                      -- who is to do it, once what it comes after is done
    parts_at        TEXT                       -- when the last of its parts ended, as told to who puts them together
);

CREATE TABLE job_after (
    job             TEXT NOT NULL REFERENCES jobs(id),
    after           TEXT NOT NULL REFERENCES jobs(id),  -- another part of the same whole
    PRIMARY KEY (job, after)
);

CREATE TABLE job_log (
    id              INTEGER PRIMARY KEY,
    job             TEXT NOT NULL REFERENCES jobs(id),
    at              TEXT NOT NULL,
    what            TEXT NOT NULL,             -- opened, given, said, added, told, handed in, passed, failed, back, done, dropped, trouble, gathered
    said            TEXT
);

CREATE TABLE meta (
    key             TEXT PRIMARY KEY,
    value           TEXT NOT NULL
);

CREATE INDEX idx_rem_active ON reminders(state, next_fire_at);
CREATE INDEX idx_shifts_state ON shifts(state);
CREATE INDEX idx_deliveries_state ON deliveries(state, bot, id);
CREATE INDEX idx_deliveries_reply ON deliveries(reply) WHERE reply IS NOT NULL;
CREATE INDEX idx_deliveries_run ON deliveries(run) WHERE run IS NOT NULL;
CREATE INDEX idx_asks_state ON asks(state, asked_at);
CREATE INDEX idx_waits_state ON waits(state, next_at);
CREATE INDEX idx_jobs_state ON jobs(state);
CREATE INDEX idx_jobs_whole ON jobs(whole) WHERE whole IS NOT NULL;
CREATE INDEX idx_job_log ON job_log(job, id);
CREATE INDEX idx_held_state ON held(state, bot, id);
