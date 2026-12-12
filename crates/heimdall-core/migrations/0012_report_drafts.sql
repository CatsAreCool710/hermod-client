-- Reports this account filled in that were not sent: the server did not
-- take them, or did not answer. Each is kept sealed like an item, so
-- what it says is readable only with this device's key. They never
-- leave the device.
CREATE TABLE report_drafts (
    -- The number the person names it by: never given to another draft.
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    -- The id the report was sent with: sent again as it was, it keeps
    -- this id, so a server that did take it keeps it once.
    uid TEXT NOT NULL UNIQUE,
    -- When it was last tried.
    at INTEGER NOT NULL,
    body BLOB NOT NULL
);
