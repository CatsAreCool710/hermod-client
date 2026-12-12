-- The SHA-256 of an item as the servers keep it: a message's sealed
-- data, or a voice message's sealed talk note. A channel's staff sign
-- it to delete someone's item in a channel that another server hosts,
-- where each server numbers items itself. Empty for items kept before
-- this, and for the app's own notes.
ALTER TABLE items ADD COLUMN sealed BLOB;
