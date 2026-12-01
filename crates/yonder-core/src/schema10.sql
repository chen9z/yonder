-- Version 10 (I1): the owner's message on WeChat waits for its bot's
-- answer, sent back when the turn it started is over (`replies`). NULL
-- for anything not answered so (reminders, commands, a message to a bot
-- in another harness). `waiting` until the turn is over, then
-- `answering` while it goes, then `answered` or `failed`; `stopped` (its
-- turn was stopped), `lost` (its terminal went first), `expired` (no
-- answer in 12 hours).
ALTER TABLE deliveries ADD COLUMN reply TEXT CHECK (reply IN ('waiting', 'answering', 'answered', 'failed', 'stopped', 'lost', 'expired'));
ALTER TABLE deliveries ADD COLUMN reply_turn INTEGER;   -- hc's turn of the terminal when it went in
ALTER TABLE deliveries ADD COLUMN reply_error TEXT;
ALTER TABLE deliveries ADD COLUMN replied_at TEXT;
CREATE INDEX idx_deliveries_reply ON deliveries(reply) WHERE reply IS NOT NULL;
