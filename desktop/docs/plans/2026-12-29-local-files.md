# Local Files: Action Items

Play music files from folders on disk in the desktop app, with or without a Jellyfin account. Design:
`desktop/docs/designs/2026-12-29-local-files.md`.

Order: Task 1 → Tasks 2, 3, 4 in parallel → Task 5 → Task 6 → Task 7. Each task: write its tests first, then
implement until `make desktop-test` (from the repo root) passes.

Do not touch `crates/lira-jellyfin/`, `downloads/`, `store/migrations/001_init.sql` or Android files.

## Task 1: Migration 2 and shared types (PR 1)

- [x] Add `crates/lira-core/src/store/migrations/002_local.sql` and register it in `store/mod.rs`:

  ```sql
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
  ```

  Every write sets `item_account_id`. The column stays nullable (SQLite cannot add a `NOT NULL` column without a
  default): a write that forgets it fails loudly on read instead of pointing at account 0.
- [x] Add to `model.rs`:

  ```rust
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct SourcedTrack { pub account: AccountId, pub track: Track }
  #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
  pub struct TrackRef { pub account: AccountId, pub id: String }
  ```
- [x] `Store::local_account() -> Result<AccountId, StoreError>`, cached after the first read.
- [x] In `store/library_write.rs`, move the artist, album and track upsert bodies into helpers that run inside a
  caller's transaction. The public async upserts call them with `KeepFavorite::No` and keep their behaviour and bumps.

  ```rust
  pub(super) enum KeepFavorite { No, Yes }   // Yes: ON CONFLICT leaves is_favorite unchanged
  pub(super) fn upsert_artists_tx(tx: &Transaction, account: AccountId, artists: &[Artist], keep: KeepFavorite) -> rusqlite::Result<()>;
  pub(super) fn upsert_albums_tx(tx: &Transaction, account: AccountId, albums: &[(Album, Vec<AlbumCredit>)], keep: KeepFavorite) -> rusqlite::Result<()>;
  pub(super) fn upsert_tracks_tx(tx: &Transaction, account: AccountId, tracks: &[Track], keep: KeepFavorite) -> rusqlite::Result<()>;
  ```
- [x] Add `store/local.rs`:

  ```rust
  pub struct LocalFileRow { pub track_id: String, pub path: PathBuf, pub size_bytes: i64, pub mtime: i64 }
  pub struct LocalFolderBatch {
      pub folder: i64,
      pub files: Vec<LocalFileRow>,                       // new or changed files only
      pub artists: Vec<Artist>,
      pub albums: Vec<(Album, Vec<AlbumCredit>)>,
      pub tracks: Vec<Track>,
      pub deleted_track_ids: Vec<String>,                 // files no longer found
  }
  impl Store {
      /// One transaction: upserts with KeepFavorite::Yes, deletes the given tracks and their `local_files` rows,
      /// then deletes local albums and artists left without tracks. Bumps `Topic::Library` once.
      pub async fn write_local_folder(&self, local: AccountId, batch: LocalFolderBatch) -> Result<(), StoreError>;
      /// One transaction: deletes the folder, its `local_files` rows, its tracks and the orphaned albums and
      /// artists. Playlist items are kept. Bumps `Topic::Library` once.
      pub async fn delete_local_folder(&self, local: AccountId, id: i64) -> Result<(), StoreError>;
      pub async fn insert_local_folder(&self, path: &Path, added_at: i64) -> Result<i64, StoreError>;
      pub async fn local_folders(&self) -> Result<Vec<(i64, PathBuf)>, StoreError>;
      pub async fn local_files_in(&self, folder: i64) -> Result<Vec<LocalFileRow>, StoreError>;
      pub async fn all_local_paths(&self) -> Result<Vec<(String, PathBuf)>, StoreError>;
  }
  ```

  An orphaned local album is one no track points at; its `album_artists` rows go with it. An orphaned local
  artist is one with no `album_artists` row.
- [x] Add `Store::sourced_tracks(&self, refs: &[TrackRef]) -> Result<HashMap<TrackRef, Track>, StoreError>` in
  `store/library.rs`. It groups refs by account and reuses the per-account track lookup. Refs whose row is gone are
  absent from the map.
- [x] `store/queue.rs`: one global saved queue.

  ```rust
  impl Store {
      pub async fn save_queue(&self, queue: &PlayQueue<TrackRef>, position_ms: i64) -> Result<(), StoreError>;
      pub async fn save_queue_position(&self, position_ms: i64) -> Result<(), StoreError>;
      pub async fn saved_queue(&self) -> Result<Option<SavedQueue>, StoreError>;  // SavedQueue holds PlayQueue<TrackRef>
  }
  ```
- [x] `playback.rs`, bridge until Task 3: the coordinator still holds `Track`s of one account. It saves refs tagged
  with its account and, on restore, keeps only refs of its account (others are dropped, like deleted songs).
  Adjust the account-switch tests that read a per-account saved queue (`an_account_switch_saves_the_old_accounts_position`
  and similar) to the global row.
- [x] Declare empty modules: `store/local_playlists.rs`, and `local/{mod.rs, ids.rs, scan.rs, tags.rs, covers.rs}`
  in `lib.rs`.
- [x] Tests:
  - A version 1 DB with a Jellyfin account, playlist items and a saved queue migrates: the local account exists,
    `item_account_id = account_id`, `queue_state` is empty.
  - `write_local_folder` inserts every row and bumps `Topic::Library` once.
  - Rewriting a track, album and artist that are favourite in SQLite with `is_favorite = false` keeps all three flags.
  - Deleted track ids remove the track and its `local_files` row; an album and artist left without tracks are
    deleted, one still credited elsewhere stays.
  - `delete_local_folder` removes its tracks and orphans, keeps playlist items, bumps once.
  - Folder round trip, cascade on folder delete, UNIQUE path.
  - Jellyfin upserts still overwrite `is_favorite` (existing sync tests unchanged).
  - `sourced_tracks` with mixed refs returns both sources and leaves out a ref whose row is gone.
  - Deleting the Jellyfin account leaves the local account.
  - Global queue saves and restores with refs of both accounts; `save_queue_position` updates only the position;
    no row gives `None`.
- [x] Stop and ask if `rusqlite_migration` refuses the `DROP TABLE`/`ALTER TABLE` pair in one migration, or if the
  helpers cannot take `&Transaction`.

## Task 2: Scanner, tags, covers, `LocalLibrary` (PR 1)

Writes only `local/`, `lira-core/Cargo.toml` and `tests/fixtures/audio/`. If the `store/local.rs` API is not
enough, stop and ask instead of editing `store/`.

- [x] Add `lofty`, `blake3`, `walkdir` to `lira-core/Cargo.toml`.
- [x] Generate fixtures in `crates/lira-core/tests/fixtures/audio/` with ffmpeg, commands in its `README.md`:
  `tagged.mp3`, `tagged.flac`, `tagged.opus` (≤ 1 s silence, title, artist, album, album artist, track 2, disc 1,
  year 2001, 1×1 embedded PNG) and `untagged.mp3`.
- [x] `local/ids.rs`:

  ```rust
  pub fn track_id(path: &Path) -> String;                      // blake3(absolute path bytes), hex, first 32
  pub fn album_id(album_artist: &str, album: &str) -> String;  // blake3("album\0" + lowercased artist + "\0" + lowercased album)
  pub fn artist_id(name: &str) -> String;                      // blake3("artist\0" + lowercased trimmed name)
  ```
- [x] `local/mod.rs` and `local/tags.rs` (`LoftyTagReader`):

  ```rust
  pub struct TagInfo {
      pub title: Option<String>, pub artists: Vec<String>, pub album: Option<String>, pub album_artist: Option<String>,
      pub disc: Option<i32>, pub track: Option<i32>, pub year: Option<i32>, pub duration_ms: Option<i64>,
      pub picture: Option<(Vec<u8>, &'static str /* "jpg" | "png" */)>,
  }
  pub trait TagReader: Send + Sync { fn read(&self, path: &Path) -> anyhow::Result<TagInfo>; }

  pub struct ScanProgress { pub folder: i64, pub seen: u32, pub changed: u32, pub unreadable: u32, pub done: bool }
  pub struct LocalFolder { pub id: i64, pub path: PathBuf, pub available: bool }

  #[derive(Clone)]
  pub struct LocalLibrary { /* store, reader, covers_dir, path index */ }
  impl LocalLibrary {
      pub async fn new(store: Store, reader: Arc<dyn TagReader>, covers_dir: PathBuf) -> Result<Self, StoreError>;
      pub async fn folders(&self) -> Result<Vec<LocalFolder>, StoreError>;
      /// Err(LocalError::Nested) when `path` is inside or contains an existing root.
      pub async fn add_folder(&self, path: PathBuf) -> Result<LocalFolder, LocalError>;
      pub async fn remove_folder(&self, id: i64) -> Result<(), LocalError>;
      /// Scans every folder, one at a time. Walk, tag reading and cover writes run on spawn_blocking; each
      /// folder's rows are then written with one `Store::write_local_folder`. Returns at once, without starting
      /// a second scan, while one is running.
      pub async fn scan(&self) -> Result<(), LocalError>;
      pub fn progress(&self) -> watch::Receiver<Option<ScanProgress>>;
      /// Sync lookup for the locator, from an in-memory index rebuilt after every scan and folder change.
      pub fn path(&self, track_id: &str) -> Option<PathBuf>;
      /// Folder tree for the Folders tab: (relative dir, track ids directly in it), per root.
      pub async fn tree(&self, folder: i64) -> Result<Vec<(PathBuf, Vec<String>)>, StoreError>;
  }
  ```
- [x] `local/scan.rs`:
  - Audio extensions, case-insensitive: `mp3 flac ogg oga opus m4a aac wav aif aiff wv ape mpc`.
  - `walkdir` with `follow_links(false)`; skip hidden directories.
  - Re-read a file only when its `size_bytes` or `mtime` differs from its `local_files` row.
  - Albums and credits come from album artist and album. Artists come from album artists only.
  - Batch rows carry `is_favorite = false`; the store keeps stored flags.
  - `Track.album_id` is `None` with no album tag.
  - `image_item_id` = album id, or the track id with no album; `image_tag` = cover hash.
  - `deleted_track_ids` = the folder's `local_files` rows whose file is gone, unless the root itself is missing.
  - Fallbacks: no title → file stem; no artist → "Unknown artist"; no album artist → first artist.
  - A reader error counts as unreadable; the track is still inserted with fallbacks.
  - `path()` index updated after `scan`, `add_folder` (which does not scan) and `remove_folder`.
- [x] `local/covers.rs`:
  - Embedded picture → write `covers_dir/<blake3(bytes) first 32>.<ext>` if missing.
  - Otherwise the first of `cover|folder|front|album` + `.jpg|.jpeg|.png` (case-insensitive) in the file's
    directory, by content hash, copied the same way.
  - Album `image_tag` = the first tagged track's tag.
- [x] Tests (fake `TagReader`, temp dir unless noted):
  - IDs: same path → same ID; different paths → different IDs; album ID ignores case.
  - First scan inserts tracks, albums, artists and credits.
  - Second scan with nothing changed reads no tags.
  - Changed `mtime` re-reads the file; the track's favourite flag survives.
  - Deleted file removes its track and `local_files` row.
  - `remove_folder` deletes its tracks; `path()` no longer finds them.
  - Missing root keeps its rows and reports `available = false`.
  - `scan` during a scan returns at once; the fake reader sees each file once.
  - Tag fallbacks; same album name under two album artists → two albums; reader error → unreadable but inserted;
    non-audio extensions skipped.
  - Covers: embedded → `<hash>.jpg` written once and used as `image_tag`; no picture plus `cover.jpg` → that file's
    hash; neither → no tag.
  - `LoftyTagReader` on the fixtures: every field read for tagged files; untagged reads empty fields, no error.
  - `add_folder` rejects nested roots both ways.
- [x] Stop and ask if `lofty` cannot give a picture's MIME type or a duration for a fixture format.

## Task 3: Mixed queue (PR 1)

- [x] `server.rs`: `pub trait Locator: Send + Sync { fn locate(&self, account: AccountId, track: &Track) -> Option<Location>; }`
- [x] `playability.rs`:

  ```rust
  impl Playability {
      pub fn new(online: bool, signed_in: Option<AccountId>, local: AccountId, downloaded: impl IntoIterator<Item = String>) -> Self;
      /// Local: always. Another account than the signed-in one: never. Signed-in: online, or downloaded.
      pub fn is_playable(&self, account: AccountId, track_id: &str) -> bool;
  }
  pub fn follow(
      online: watch::Receiver<bool>,
      downloaded: watch::Receiver<HashSet<String>>,
      signed_in: watch::Receiver<Option<Account>>,
      local: AccountId,
  ) -> watch::Receiver<Playability>;
  ```
- [x] `playback.rs`:
  - `PlaybackHandle::play(tracks: Vec<SourcedTrack>, start_index, source_name)` and `add_to_queue(Vec<SourcedTrack>)`;
    the coordinator holds `PlayQueue<SourcedTrack>` and `PlaybackState`'s queue carries `SourcedTrack`.
  - `CoordinatorDeps.account` is the signed-in Jellyfin account, used only for playability and reporting. A change
    no longer reloads or clears the queue.
  - Restore the queue once at spawn from `queue_state`, via `sourced_tracks`, dropping refs whose rows are gone.
  - After sign-out, the live queue keeps Jellyfin entries as unplayable until restart.
- [x] `report.rs`, `history.rs`: report or record a pending play only when the song's account is the signed-in
  Jellyfin account. Local songs are never reported.
- [x] `lira-desktop`, signature changes only:
  - `services.rs`: `StreamLocator`/`SongLocator` take the account and return `None` for any account other than the
    signed-in one; `playability::follow` gets the account receiver and the local account.
  - `play`/`add_to_queue` call sites in `app.rs`, `library.rs`, `message.rs`, `widget/track_row.rs`,
    `screen/{album, artist, playlist, search, songs}.rs` wrap tracks with the screen's account.
  - `player_bar.rs`, `queue_panel.rs`, `mpris.rs` read `.track` from `SourcedTrack`.
- [x] Tests:
  - Existing coordinator tests moved to `SourcedTrack`.
  - Mixed queue (local, Jellyfin, local) preloads across sources.
  - Account change does not clear the queue.
  - After sign-out, Jellyfin entries are skipped.
  - A local song sends no play report and no pending play.
  - Coordinator restores a mixed saved queue; restore drops refs whose rows are gone.
  - `Playability`: local always playable, also offline; another account never; signed-in account follows the
    existing 4 cases.
- [x] Stop and ask if a test relies on the queue resetting on sign-out in a way the design does not cover.

## Task 4: Local favourites and `LocalPlaylists` (PR 3)

- [ ] `favorites.rs`: `Favorites::set(account, kind, id, on)` writes SQLite only for the local account.
- [ ] `playlists.rs` with SQL in `store/local_playlists.rs`:

  ```rust
  #[derive(Clone)]
  pub struct LocalPlaylists { /* store */ }
  impl LocalPlaylists {
      pub async fn create(&self, name: &str, items: &[TrackRef]) -> Result<String, StoreError>; // id = "local-" + uuid v4
      pub async fn add(&self, playlist_id: &str, items: &[TrackRef]) -> Result<(), StoreError>;
      pub async fn remove(&self, playlist_id: &str, position: i32) -> Result<(), StoreError>;
      pub async fn rename(&self, playlist_id: &str, name: &str) -> Result<(), StoreError>;
      pub async fn delete(&self, playlist_id: &str) -> Result<(), StoreError>;
      /// Local copy "<name> (local)" of a Jellyfin playlist's items followed by `extra`.
      pub async fn copy_with(&self, from: AccountId, playlist_id: &str, extra: &[TrackRef]) -> Result<String, StoreError>;
      /// One entry per position; None when the item's track row no longer exists.
      pub async fn items(&self, playlist_id: &str) -> Result<Vec<Option<SourcedTrack>>, StoreError>;
  }
  ```
- [ ] `store/library.rs`: Playlists and Favourites list queries taking `(signed_in: Option<AccountId>, local: AccountId)`
  and returning `(AccountId, row)`, signed-in account's rows first, then local, each sorted by `sort_name`. Add them
  beside the single-account ones. `playlist_tracks` honours `item_account_id`.
- [ ] `store/library_write.rs`: Jellyfin playlist item writes set `item_account_id = account_id`.
- [ ] Tests:
  - `LocalPlaylists`: create with mixed refs; `items` → `None` for a deleted row; `copy_with` keeps source order,
    appends `extra`, leaves the Jellyfin playlist unchanged; remove renumbers positions.
  - `Favorites::set` on the local account never calls the server fake.

## Task 5: Desktop wiring and local-only mode (PR 2)

- [x] Add `rfd` to `lira-desktop/Cargo.toml` (default features off, `xdg-portal`; 0.18 has no `tokio` feature).
- [x] `Services` gains `local: LocalLibrary` (built with `LoftyTagReader` and `<cache>/local-covers`) and
  `local_account: AccountId`. Spawn `scan()` at startup.
- [x] `CompositeLocator`: local account → `Location::File(local.path(id)?)`; otherwise the `SongLocator`.
- [x] `CoverCache` also finds `<cache>/local-covers/<tag>.*` by tag. A local tag with no file returns `None` and
  never fetches over HTTP.
- [x] `State::Shell` holds `jellyfin: Option<Account>`:
  - Sign-in shows "Use local files only": sets `local_only = 1`, opens the shell without an account.
  - At startup, no restored account plus `local_only = 1` opens the shell directly.
  - Account shows "Sign in to Jellyfin" with no account. Signing in clears `local_only`.
  - Signing out returns to the sign-in screen.
- [x] With no Jellyfin account the sidebar shows Local files and Account only. Add `Section::Local` with an empty
  placeholder screen.
- [x] Tests:
  - `CompositeLocator`: local account → `Location::File`; local id with no path → `None`; signed-in account → the
    `SongLocator` result; another account → `None`.
  - `CoverCache`: a tag with a file in `local-covers` loads with no fetch; a local tag with no file returns `None`
    and never calls the fake source.
- [ ] Manual check: fresh profile → "Use local files only" → shell opens. Restart → shell opens directly. Sign in
  from Account → Jellyfin sections appear and the queue survives.
- [x] Stop and ask if `State::Shell` assumes an account in more places than these.

## Task 6: Local files section (PR 2)

- [x] `screen/local.rs`: tabs Albums, Artists, Songs (existing screens with `services.local_account`) and Folders.
- [x] Folders tab:
  - Root list with path, "unavailable" when missing.
  - Rows expand into sub-folders from `tree()`; each row has Play and Add to queue.
  - Add folder (`rfd::AsyncFileDialog::pick_folder`), Remove (with confirmation), Rescan.
  - Progress line: "Scanning <folder>: <seen> files" and "<n> files could not be read".
  - Nested-root errors show as a notice.
- [x] Empty library shows an empty state with Add folder.
- [x] Local album, artist and track rows hide the download button, the heart and "Add to playlist".
- [x] "Save queue as playlist" disabled while the queue holds a local song.
- [x] The top search field searches the local account while the Local section is open.
- [x] Album and artist pages opened from Local stay on the local account (the page stack carries the account).
- [ ] Manual check: add a folder of mixed formats, browse, play an album gaplessly; seek; MPRIS shows title and
  cover; offline, local songs still play; rename a file and Rescan → old entry gone, new one present; remove the
  folder → songs vanish.
- [x] Stop and ask if album or artist pages read `Shell.account` directly, so carrying the account would reshape
  `Navigation` or `Content`.

## Task 7: Mixed playlists and favourites UI (PR 3)

- [ ] `Services` gains `local_playlists: LocalPlaylists`.
- [ ] With no Jellyfin account the sidebar also shows Playlists and Favourites.
- [ ] Local song rows show the heart and "Add to playlist". "Save queue as playlist" is enabled for every queue and
  makes a local playlist when the queue holds any local song, else a Jellyfin playlist.
- [ ] Playlists lists Jellyfin and local playlists, local ones with a "Local" badge. Add "New local playlist", rename
  and delete for local playlists.
- [ ] A local playlist page plays its mixed items. Unplayable items are greyed out; missing ones show as
  "Unavailable song". Each item has a context-menu Remove.
- [ ] Playlist picker:
  - Local playlist: accepts any song.
  - Jellyfin playlist with only Jellyfin songs: as today.
  - Jellyfin playlist with a local song in the selection: dialog "Jellyfin playlists can't hold local files. Lira
    will make a local copy, '<name> (local)', with this song added. The Jellyfin playlist stays as it is, so you'll
    have two versions." Confirm → `copy_with`.
- [ ] The heart works on local songs, offline too. Favourites lists both sources, with the badge.
- [ ] Switch the screens to the two-account queries and delete the old single-account ones in `store/library.rs`.
- [ ] `desktop/PLAN.md`: replace "Local library later" with a pointer to this plan.
- [ ] Manual check: local playlist with 2 local and 2 Jellyfin songs plays through; adding a local song to a
  Jellyfin playlist shows the warning, makes the copy and leaves the server playlist unchanged; favourite a local
  song offline; sign out → the local playlist shows its Jellyfin items as "Unavailable song".

## Done

- [ ] `make desktop-test` and `make test` pass.
- [ ] All manual checks above, in one session, against the real server and a real music folder.
- [ ] PRs, stacked, each merged before the next: PR 1 (Tasks 1–3), PR 2 (Tasks 5–6), PR 3 (Tasks 4, 7).
  Follow-ups not in these PRs: file watching, `.m3u` export, local songs in Home or the main search.
