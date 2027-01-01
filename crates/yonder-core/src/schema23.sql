-- Version 22 to 23: what the owner hands over is no longer written
-- down, and what is new for them is (ADR 0085).

DELETE FROM deliveries WHERE state = 'pending' AND body LIKE '[yonder kind=job %';
DROP TABLE job_log;
DROP TABLE job_after;
DROP TABLE jobs;

CREATE TABLE news (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    bot             TEXT NOT NULL,
    said            TEXT NOT NULL,             -- its words, cut short; why, of a bot at an error
    failed          INTEGER NOT NULL DEFAULT 0,  -- it could not be done; with no delivery, the bot is at an error
    line            TEXT,                      -- the row in its conversation
    delivery        INTEGER REFERENCES deliveries(id),  -- the reminder's or the wait's it came of
    at              TEXT NOT NULL
);
