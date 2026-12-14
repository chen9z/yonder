-- Version 13 to 14: no more Feishu (ADR 0038). Its links go, and `me`
-- (how a mention of a bot in a Feishu group was known) with them; a
-- message from it still waiting for its answer fails as it is answered,
-- its link gone.

CREATE TABLE links_v14 (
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
INSERT INTO links_v14 (bot, platform, account, owner, base_url, cursor, context, state, reason, linked_at, heard_at, updated_at)
    SELECT bot, platform, account, owner, base_url, cursor, context, state, reason, linked_at, heard_at, updated_at FROM links WHERE platform = 'wechat';
DROP TABLE links;
ALTER TABLE links_v14 RENAME TO links;
