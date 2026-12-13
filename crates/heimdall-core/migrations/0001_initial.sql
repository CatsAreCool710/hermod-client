-- A device's own history of its conversations: text messages and voice
-- turns, sent and received, live or caught up. Who and what are sealed
-- with this device's history key; when, how long and whether heard are
-- not, to list and prune them.
CREATE TABLE items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    room TEXT NOT NULL,
    -- The server's number for it, 0 if it was never stored there.
    seq INTEGER NOT NULL DEFAULT 0,
    -- When it was sent, by the sender's signed clock.
    at INTEGER NOT NULL,
    -- 0: text; 1: voice.
    kind INTEGER NOT NULL,
    own INTEGER NOT NULL,
    -- A message's id or a turn's, so a copy that comes twice is kept once.
    uid TEXT NOT NULL,
    who BLOB NOT NULL,
    body BLOB,
    millis INTEGER NOT NULL DEFAULT 0,
    heard INTEGER NOT NULL DEFAULT 1,
    -- For a stored turn not downloaded yet: its epoch and sealed note.
    epoch INTEGER NOT NULL DEFAULT 0,
    size INTEGER NOT NULL DEFAULT 0,
    -- A reply names the message it answers by that message's id, which
    -- came inside the sealed message. Kept like the item's own id: in
    -- this file, which is encrypted as a whole.
    reply TEXT,
    -- Reactions to the item: who reacted with what, sealed like the
    -- item's sender and body (with this device's key, bound to the
    -- item), so the file alone does not say who reacted to what.
    reactions BLOB,
    -- What a turn's audio is encoded with: "opus", or "codec2_1600" for
    -- very low quality.
    codec TEXT NOT NULL DEFAULT 'opus',
    -- Where a message of this device's own stands while it has not gone:
    -- 0 for one that went (and for everything from others), 1 for one
    -- that waits to be sent because the server that hosts its
    -- conversation does not answer, 2 for one this device gave up on.
    unsent INTEGER NOT NULL DEFAULT 0,
    -- The SHA-256 of the item as the servers keep it: a message's sealed
    -- data, or a voice message's sealed talk note. A channel's staff sign
    -- it to delete someone's item in a channel that another server hosts,
    -- where each server numbers items itself. Empty for the app's own
    -- notes.
    sealed BLOB,
    UNIQUE (room, uid)
);

CREATE INDEX items_room ON items (room, kind, id);
CREATE INDEX items_seq ON items (room, seq);
CREATE INDEX items_reply ON items (room, reply) WHERE reply IS NOT NULL;

-- How far this device has caught up with each room's stored history.
CREATE TABLE cursors (
    room TEXT PRIMARY KEY,
    text_seq INTEGER NOT NULL DEFAULT 0,
    voice_seq INTEGER NOT NULL DEFAULT 0
);

-- Items deleted for everyone, or here, by their id: a copy the server
-- sends again is not kept again. Kept as long as the keys that could open
-- such a copy may be.
CREATE TABLE removed (
    room TEXT NOT NULL,
    uid TEXT NOT NULL,
    at INTEGER NOT NULL,
    PRIMARY KEY (room, uid)
);

-- Channels' welcome messages as read here, sealed like the items: to show
-- them again, and to seal them again for those who join later.
CREATE TABLE welcomes (
    room TEXT PRIMARY KEY,
    note BLOB NOT NULL
);

-- Messages this device sent that the server has not numbered yet, by the
-- hash of their sealed bytes. A device cannot open its own message when it
-- comes back (MLS opens a message once, and never its sender's own), so
-- this is how it knows which of its items the server's number is for.
CREATE TABLE sent (
    room TEXT NOT NULL,
    hash BLOB NOT NULL,
    uid TEXT NOT NULL,
    at INTEGER NOT NULL,
    PRIMARY KEY (room, hash)
);

-- Small things this device remembers having shown, by name: the hash of
-- the server's message of the day last said, so it is not said again at
-- every login.
CREATE TABLE seen (
    name TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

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
