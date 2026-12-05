-- Version 11 to 12: a bot may be linked to Feishu as well as WeChat, a
-- link a row of each (`(bot, platform)`), and a Feishu link knows how a
-- mention of its bot in a group is (`me`).

CREATE TABLE links_v12 (
    bot             TEXT NOT NULL,
    platform        TEXT NOT NULL CHECK (platform IN ('wechat', 'feishu')),
    account         TEXT NOT NULL,             -- the bot's id there: iLink's, or its Feishu app's
    owner           TEXT NOT NULL,             -- who linked it: the only one it hears and answers
    base_url        TEXT NOT NULL,             -- where its calls go
    cursor          TEXT NOT NULL DEFAULT '',  -- where the next poll for messages starts (WeChat)
    context         TEXT,                      -- what a reply to the owner's latest message carries; on Feishu, its chat
    me              TEXT,                      -- how a mention of it in a group is known (Feishu): ids and name, a line each
    state           TEXT NOT NULL CHECK (state IN ('linked', 'revoked')),
    reason          TEXT,                      -- why revoked
    linked_at       TEXT NOT NULL,
    heard_at        TEXT,                      -- the owner's latest message
    updated_at      TEXT NOT NULL,

    PRIMARY KEY (bot, platform)
);
INSERT INTO links_v12 (bot, platform, account, owner, base_url, cursor, context, state, reason, linked_at, heard_at, updated_at)
    SELECT bot, platform, account, owner, base_url, cursor, context, state, reason, linked_at, heard_at, updated_at FROM links;
DROP TABLE links;
ALTER TABLE links_v12 RENAME TO links;
