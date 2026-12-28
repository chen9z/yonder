-- Version 21 to 22: a worker that stopped without a word is told so first (ADR 0070).

ALTER TABLE shifts ADD COLUMN nudged INTEGER NOT NULL DEFAULT 0;
