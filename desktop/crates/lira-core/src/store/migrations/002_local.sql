INSERT INTO accounts (kind, server_id, server_url, server_name, user_id, user_name)
  VALUES ('local', '', '', 'Local files', '', '');

CREATE TABLE local_folders (
  id INTEGER PRIMARY KEY,
  path TEXT NOT NULL UNIQUE,
  added_at INTEGER NOT NULL
);
CREATE TABLE local_files (
  track_id TEXT PRIMARY KEY,
  folder_id INTEGER NOT NULL REFERENCES local_folders(id) ON DELETE CASCADE,
  path TEXT NOT NULL UNIQUE,
  size_bytes INTEGER NOT NULL,
  mtime INTEGER NOT NULL
);
CREATE INDEX local_files_folder ON local_files(folder_id);

-- The account a playlist item's track belongs to; differs from account_id only in local playlists.
ALTER TABLE playlist_items ADD COLUMN item_account_id INTEGER;
UPDATE playlist_items SET item_account_id = account_id;

DROP TABLE queue_state;
CREATE TABLE queue_state (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  queue_json TEXT NOT NULL,
  position_ms INTEGER NOT NULL
);
