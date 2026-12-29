CREATE TABLE accounts (
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL CHECK (kind IN ('jellyfin', 'local')),
  server_id TEXT NOT NULL, server_url TEXT NOT NULL, server_name TEXT NOT NULL,
  user_id TEXT NOT NULL, user_name TEXT NOT NULL,
  UNIQUE (kind, server_id, user_id)
);
-- artists, albums and tracks have an explicit integer `pk` because the FTS tables point at it:
-- an implicit rowid may be renumbered by VACUUM, which would silently break external-content FTS.
CREATE TABLE artists (
  pk INTEGER PRIMARY KEY,
  account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  id TEXT NOT NULL, name TEXT NOT NULL, sort_name TEXT NOT NULL COLLATE NOCASE,
  image_tag TEXT, is_favorite INTEGER NOT NULL,
  UNIQUE (account_id, id)
);
CREATE INDEX artists_sort ON artists(account_id, sort_name);
CREATE TABLE albums (
  pk INTEGER PRIMARY KEY,
  account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  id TEXT NOT NULL, name TEXT NOT NULL, sort_name TEXT NOT NULL COLLATE NOCASE,
  artist_name TEXT NOT NULL, year INTEGER, image_tag TEXT, is_favorite INTEGER NOT NULL,
  date_created INTEGER,
  UNIQUE (account_id, id)
);
CREATE INDEX albums_sort ON albums(account_id, sort_name);
CREATE INDEX albums_created ON albums(account_id, date_created);
CREATE TABLE album_artists (
  account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  album_id TEXT NOT NULL, artist_id TEXT NOT NULL, position INTEGER NOT NULL,
  PRIMARY KEY (account_id, album_id, artist_id)
);
CREATE INDEX album_artists_artist ON album_artists(account_id, artist_id);
CREATE TABLE tracks (
  pk INTEGER PRIMARY KEY,
  account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  id TEXT NOT NULL, name TEXT NOT NULL COLLATE NOCASE,
  album_id TEXT, album_name TEXT, artist_names TEXT NOT NULL,
  disc_number INTEGER, track_number INTEGER, duration_ms INTEGER,
  image_item_id TEXT, image_tag TEXT, is_favorite INTEGER NOT NULL, date_created INTEGER,
  UNIQUE (account_id, id)
);
CREATE INDEX tracks_name ON tracks(account_id, name);
CREATE INDEX tracks_album ON tracks(account_id, album_id);
CREATE TABLE playlists (
  account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  id TEXT NOT NULL, name TEXT NOT NULL, sort_name TEXT NOT NULL COLLATE NOCASE, image_tag TEXT,
  PRIMARY KEY (account_id, id)
);
CREATE TABLE playlist_items (
  account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  playlist_id TEXT NOT NULL, position INTEGER NOT NULL, track_id TEXT NOT NULL,
  PRIMARY KEY (account_id, playlist_id, position)
);
CREATE INDEX playlist_items_track ON playlist_items(account_id, track_id);
CREATE TABLE sync_state (
  account_id INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
  changes_since INTEGER, last_deletion_check INTEGER
);
CREATE TABLE download_collections (
  account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK (kind IN ('album', 'playlist', 'favourites')),
  id TEXT NOT NULL,  -- '' for favourites
  added_at INTEGER NOT NULL,
  PRIMARY KEY (account_id, kind, id)
);
CREATE TABLE downloads (
  account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  track_id TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('queued', 'downloading', 'done', 'failed')),
  file_name TEXT, size_bytes INTEGER, quality TEXT, attempts INTEGER NOT NULL DEFAULT 0, failure TEXT,
  PRIMARY KEY (account_id, track_id)
);
CREATE INDEX downloads_state ON downloads(account_id, state);
CREATE TABLE queue_state (
  account_id INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
  queue_json TEXT NOT NULL, position_ms INTEGER NOT NULL
);
CREATE TABLE pending_plays (
  id INTEGER PRIMARY KEY,
  account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  track_id TEXT NOT NULL, played_at INTEGER NOT NULL
);
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);

-- External-content FTS5 tables, kept in step by triggers on INSERT, UPDATE and DELETE of the base table.
CREATE VIRTUAL TABLE artists_fts USING fts5(name, content='artists', content_rowid='pk', tokenize='unicode61 remove_diacritics 2');
CREATE VIRTUAL TABLE albums_fts USING fts5(name, artist_name, content='albums', content_rowid='pk', tokenize='unicode61 remove_diacritics 2');
CREATE VIRTUAL TABLE tracks_fts USING fts5(name, artist_names, album_name, content='tracks', content_rowid='pk', tokenize='unicode61 remove_diacritics 2');

CREATE TRIGGER artists_ai AFTER INSERT ON artists BEGIN
  INSERT INTO artists_fts(rowid, name) VALUES (new.pk, new.name);
END;
CREATE TRIGGER artists_ad AFTER DELETE ON artists BEGIN
  INSERT INTO artists_fts(artists_fts, rowid, name) VALUES ('delete', old.pk, old.name);
END;
CREATE TRIGGER artists_au AFTER UPDATE ON artists BEGIN
  INSERT INTO artists_fts(artists_fts, rowid, name) VALUES ('delete', old.pk, old.name);
  INSERT INTO artists_fts(rowid, name) VALUES (new.pk, new.name);
END;

CREATE TRIGGER albums_ai AFTER INSERT ON albums BEGIN
  INSERT INTO albums_fts(rowid, name, artist_name) VALUES (new.pk, new.name, new.artist_name);
END;
CREATE TRIGGER albums_ad AFTER DELETE ON albums BEGIN
  INSERT INTO albums_fts(albums_fts, rowid, name, artist_name) VALUES ('delete', old.pk, old.name, old.artist_name);
END;
CREATE TRIGGER albums_au AFTER UPDATE ON albums BEGIN
  INSERT INTO albums_fts(albums_fts, rowid, name, artist_name) VALUES ('delete', old.pk, old.name, old.artist_name);
  INSERT INTO albums_fts(rowid, name, artist_name) VALUES (new.pk, new.name, new.artist_name);
END;

CREATE TRIGGER tracks_ai AFTER INSERT ON tracks BEGIN
  INSERT INTO tracks_fts(rowid, name, artist_names, album_name) VALUES (new.pk, new.name, new.artist_names, new.album_name);
END;
CREATE TRIGGER tracks_ad AFTER DELETE ON tracks BEGIN
  INSERT INTO tracks_fts(tracks_fts, rowid, name, artist_names, album_name) VALUES ('delete', old.pk, old.name, old.artist_names, old.album_name);
END;
CREATE TRIGGER tracks_au AFTER UPDATE ON tracks BEGIN
  INSERT INTO tracks_fts(tracks_fts, rowid, name, artist_names, album_name) VALUES ('delete', old.pk, old.name, old.artist_names, old.album_name);
  INSERT INTO tracks_fts(rowid, name, artist_names, album_name) VALUES (new.pk, new.name, new.artist_names, new.album_name);
END;
