-- Version 12 to 13: a reminder may say how to do it, in a file of its
-- own in reminders/ (`how`), read at each firing.

ALTER TABLE reminders ADD COLUMN how TEXT;
