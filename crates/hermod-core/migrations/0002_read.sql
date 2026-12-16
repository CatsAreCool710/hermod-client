-- Whether a text message was read, on this device or, by the account's
-- read marks, on another. What was kept before is read.
ALTER TABLE items ADD COLUMN read INTEGER NOT NULL DEFAULT 1;
