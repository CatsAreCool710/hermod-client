-- Where a message of this device's own stands while it has not gone:
-- 0 for one that went (and for everything from others), 1 for one that
-- waits to be sent because the server that hosts its conversation does
-- not answer, 2 for one this device gave up on.
ALTER TABLE items ADD COLUMN unsent INTEGER NOT NULL DEFAULT 0;
