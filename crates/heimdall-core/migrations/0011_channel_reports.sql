-- Reports that members of a channel sent to this account as one of the
-- channel's staff. Each is kept sealed like an item, so what it says
-- is readable only with this device's key. They are not part of the
-- channel's history: clearing the history leaves them, and leaving the
-- channel deletes them.
CREATE TABLE channel_reports (
    -- The number the staff name it by: never given to another report.
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    room TEXT NOT NULL,
    -- The id its reporter's app gave it: one that comes twice is kept
    -- once.
    uid TEXT NOT NULL,
    -- When this device took it from the inbox.
    at INTEGER NOT NULL,
    body BLOB NOT NULL,
    UNIQUE (room, uid)
);
