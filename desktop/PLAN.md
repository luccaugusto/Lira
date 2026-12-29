# Lira Desktop — Implementation Plan

## Goal

A native Linux desktop client for Jellyfin music, written in Rust, with the Android app's behaviour where it matters: the Spotify-style queue, offline-first library, reliable downloads, offline mode, play reporting, favourites and playlist editing, plus gapless playback and ReplayGain. Lightweight: one native binary, no web view, no JVM. Feature parity with Android is not a goal; the two apps share behaviour rules (from `../PLAN.md`), not code.

Later, not in this plan: playing local music files beside Jellyfin. The design keeps a seam for it (see "Local library later").

## Source

- Android design and behaviour rules: `../PLAN.md` (queue, shuffle, sync, downloads, offline sections).
- Android logic to port: `../shared/src/commonMain/kotlin/dev/lira/` (non-UI code, ~3.9k lines) and its tests in `../shared/src/commonTest/`.
- Decisions taken with the user: Rust; iced UI; lives in `desktop/` in this repo; v1 = core player, downloads + offline, favourites + playlist editing, gapless + ReplayGain.

## Stack

| Concern | Choice |
|---|---|
| Language | Rust, edition 2024, stable toolchain pinned in `desktop/rust-toolchain.toml` |
| UI | `iced` (features: `tokio`, `image`, `advanced`) with its default renderer (wgpu, tiny-skia fallback) |
| Async | `tokio` (iced runs on it through its `tokio` feature, so one runtime) |
| HTTP | `reqwest` (rustls, `json`, `stream`); hand-written Jellyfin client, no SDK |
| Database | `rusqlite` (`bundled`) + `rusqlite_migration`; FTS5 for search |
| Playback | libmpv through the `libmpv2` crate (system `libmpv.so.2`) |
| Media keys / desktop integration | MPRIS through the `mpris-server` crate |
| Secrets | `keyring` with features `async-secret-service`, `tokio`, `crypto-rust` (pure-Rust zbus, no libdbus); falls back to a 0600 file when no Secret Service provider is running |
| Network state | NetworkManager over D-Bus (`zbus`); assumes "connected" when NetworkManager is absent |
| Paths | `directories` (XDG): data `~/.local/share/lira`, cache `~/.cache/lira` |
| Misc | `serde`, `serde_json`, `thiserror`, `anyhow` (binary only), `async-trait`, `tracing`, `uuid`, `time`, `httpdate`, `lru`, `rand` |
| Test-only | `wiremock`, `tempfile`, `tokio` test macros |

Pin exact versions at scaffold time (Task 1) and commit `Cargo.lock`.

## Architecture

```
desktop/
  Cargo.toml                 workspace
  crates/lira-core/          domain + services; no UI, no libmpv, no D-Bus
  crates/lira-jellyfin/      HTTP implementation of lira-core's server traits
  crates/lira-desktop/       binary: iced UI, mpv backend, MPRIS, keyring, NetworkManager
  packaging/                 .desktop file, Arch PKGBUILD
```

Dependency direction: `lira-desktop → lira-jellyfin → lira-core`. `lira-core` defines every trait that touches the outside world (server, audio backend, network monitor, secret store, clock); the other crates implement them. This keeps all behaviour testable with `cargo test -p lira-core` and no system libraries.

**Rules carried over from Android:**
- Offline-first: screens read only from SQLite; the network only fills it.
- Per-account data: every row belongs to one account and is deleted with it.
- The app owns the queue; mpv only ever holds the current song and the next one (for gapless).

**State and events.** Each service publishes its state through a `tokio::sync::watch` channel (the `StateFlow` equivalent). The UI turns those into iced `Subscription`s. Writes to the database bump a generation counter per topic (`Library`, `Downloads`, `Queue`, `Settings`), and screens re-run their queries when a topic they show changes. That replaces Room's observable queries.

**Database access.** `Store` wraps one `rusqlite::Connection` (WAL mode, `foreign_keys=ON`) in `Arc<Mutex<_>>`; every async method runs its SQL in `tokio::task::spawn_blocking`. One connection is enough at this scale (tens of thousands of songs).

**UI layout (desktop, not the phone's):** a left sidebar (Home, Albums, Artists, Songs, Playlists, Favourites, Downloads, Account), a search field at the top, the content in the middle, a player bar at the bottom, and the queue as a right-hand panel that can be toggled. Long lists use a virtual list widget (fixed row height, rows loaded in pages of 200 as they scroll into view). Keyboard: Space play/pause, Ctrl+F search, Ctrl+Right/Left next/previous, Ctrl+Q quit. Closing the window quits the app; there is no tray icon in v1.

**Playback pipeline.** `PlaybackCoordinator` (in `lira-core`) owns the `PlayQueue`, turns user commands into backend calls and backend events into queue moves, saves the queue, and feeds the play reporter. `MpvBackend` (in `lira-desktop`) implements `AudioBackend`. Gapless works by keeping the next song loaded in mpv's playlist (`gapless-audio=weak`); ReplayGain is mpv's `replaygain` option (setting: Off / Track / Album, default Album). Streams send the token as an HTTP header, never in the URL: only `X-Emby-Token: <token>`, because mpv's `http-header-fields` is a comma-separated list and the `MediaBrowser …` header contains commas.

**Where the desktop differs from Android, on purpose:**
- No 500 MB disk cache for streamed songs: mpv's in-memory demuxer cache (`demuxer-max-bytes=64MiB`) covers short drops on a desktop connection.
- Sync runs at start, every 6 hours while the app is open, and on "Sync now". Nothing runs while the app is closed.
- Downloads run while the app is open; no background service.
- Queue reordering uses Move up / Move down / Remove buttons and keyboard shortcuts in v1. Dragging is a follow-up.

### Local library later

- `accounts.kind` is `'jellyfin'` or `'local'` from the start; every library row is keyed by `account_id`, not by server and user.
- Playback resolves a song through `Locator::locate(&Track) -> Option<Location>`, and `Location` is already either a stream or a file path. A local account only needs its own locator and a folder scanner that writes through the existing `Store` upserts.
- The queue is saved per account as track ids; a queue that mixes sources would need `PlayQueue<(AccountId, String)>` and a global `queue_state`, which is a later migration.
- Nothing else is built for local files in v1.

## Contracts

These are fixed. Workers implement them; changing one goes back to planning.

### Schema (migration 1, `crates/lira-core/src/store/migrations/001_init.sql`)

```sql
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
-- (triggers: <table>_ai, <table>_ad, <table>_au for artists, albums, tracks)
```

Upserts use `INSERT … ON CONFLICT (account_id, id) DO UPDATE`, never `INSERT OR REPLACE`, so `pk` (and the FTS row) stays stable. Other tables join on `(account_id, id)`; `pk` is only for FTS. The access token is not in the database; it lives in the secret store, keyed by account id.

### Core traits (`crates/lira-core/src/server.rs`, `playback.rs`, `platform.rs`)

Every async trait uses `#[async_trait::async_trait]`, so services hold them as `Arc<dyn Trait>`; no generics over servers. `PlayReport` (the `Started`/`Progress`/`Stopped` enum from `PlayReporter.kt`) lives in `model.rs` (Task 2) so `server.rs` compiles before Task 12.

```rust
pub type AccountId = i64;

pub enum LibraryKind { Artists, Albums, Tracks, Playlists }

/// Items already mapped to rows; mapping from Jellyfin JSON lives in lira-jellyfin.
pub enum RemoteItems { Artists(Vec<Artist>), Albums(Vec<(Album, Vec<AlbumCredit>)>), Tracks(Vec<Track>), Playlists(Vec<Playlist>) }
pub struct RemotePage { pub items: RemoteItems, pub total: u32, pub server_time_ms: Option<i64> }

#[async_trait::async_trait]
pub trait LibrarySource: Send + Sync {
    async fn items(&self, kind: LibraryKind, start: u32, limit: u32, changed_since_ms: Option<i64>) -> Result<RemotePage, ServerError>;
    async fn items_by_ids(&self, kind: LibraryKind, ids: &[String]) -> Result<RemoteItems, ServerError>;
    async fn ids(&self, kind: LibraryKind) -> Result<HashSet<String>, ServerError>;
    async fn favorite_ids(&self, kind: LibraryKind) -> Result<HashSet<String>, ServerError>;
    async fn playlist_track_ids(&self, playlist_id: &str) -> Result<Vec<String>, ServerError>;
}
#[async_trait::async_trait]
pub trait PlayReportServer: Send + Sync { async fn send(&self, report: &PlayReport) -> Result<(), ServerError>; }
#[async_trait::async_trait]
pub trait PlayHistoryServer: Send + Sync { async fn mark_played(&self, track_id: &str, played_at_ms: i64) -> Result<(), ServerError>; }
#[async_trait::async_trait]
pub trait PlaylistServer: Send + Sync {
    async fn create(&self, name: &str, track_ids: &[String]) -> Result<String, ServerError>;
    async fn add(&self, playlist_id: &str, track_ids: &[String]) -> Result<(), ServerError>;
}
#[async_trait::async_trait]
pub trait FavoriteServer: Send + Sync { async fn set_favorite(&self, item_id: &str, on: bool) -> Result<(), ServerError>; }
/// Whether the signed-in account's server answers `GET /System/Info/Public` within 8 s.
#[async_trait::async_trait]
pub trait ServerReachability: Send + Sync { async fn check(&self) -> bool; }
pub trait DownloadSource: Send + Sync {
    fn song_url(&self, track_id: &str, quality: DownloadQuality) -> Option<String>;
    fn cover_url(&self, item_id: &str, tag: &str) -> Option<String>;
    fn headers(&self) -> Vec<(String, String)>;
}

#[derive(thiserror::Error, Debug)]
pub enum ServerError {
    #[error("Couldn't reach the server.")] Unreachable,
    #[error("The server answered with HTTP {0}.")] Status(u16),
    #[error("{0}")] Other(String),
}

/// Stream headers must not contain commas (mpv splits `http-header-fields` on them): Jellyfin streams use only `X-Emby-Token`.
pub enum Location { Stream { url: String, headers: Vec<(String, String)> }, File(PathBuf) }
pub trait Locator: Send + Sync { fn locate(&self, track: &Track) -> Option<Location>; }

pub enum ReplayGain { Off, Track, Album }
/// Identifies one loaded entry; events carry the token of the entry they are about.
pub type EntryToken = u64;
/// Built with an `mpsc::UnboundedSender<BackendEvent>` (backend → coordinator); constructors are backend-specific.
pub trait AudioBackend: Send + 'static {
    /// Replaces what is playing. `next` is preloaded for gapless playback.
    fn load(&mut self, current: (EntryToken, Location), next: Option<(EntryToken, Location)>, start_ms: u64, paused: bool);
    fn set_next(&mut self, next: Option<(EntryToken, Location)>);
    fn set_paused(&mut self, paused: bool);
    fn seek(&mut self, position_ms: u64);
    fn stop(&mut self);
    fn set_volume(&mut self, percent: u8);
    fn set_replay_gain(&mut self, mode: ReplayGain);
}
pub enum BackendEvent {
    Position { token: EntryToken, position_ms: u64, duration_ms: Option<u64> },
    Paused(bool),
    /// The backend moved on to the preloaded entry `token` by itself.
    AdvancedToNext { token: EntryToken },
    /// Entry `token` ended and nothing was preloaded.
    Ended { token: EntryToken, position_ms: u64 },
    Failed { token: EntryToken, reason: String },
}
// The coordinator makes a fresh token for every load/set_next and ignores events whose token is not
// the current or the preloaded entry. AdvancedToNext for a next that was since replaced still moves the
// queue to the song that is actually playing (the one the token names), then recomputes `set_next`.

pub trait NetworkMonitor: Send + Sync {
    fn connected(&self) -> watch::Receiver<bool>;
    /// None when unknown; Wi-Fi-only downloads then run.
    fn on_wifi(&self) -> watch::Receiver<Option<bool>>;
}
pub trait SecretStore: Send + Sync {
    fn load(&self, account: AccountId) -> anyhow::Result<Option<String>>;
    fn save(&self, account: AccountId, token: &str) -> anyhow::Result<()>;
    fn clear(&self, account: AccountId) -> anyhow::Result<()>;
}
```

### Queue (`crates/lira-core/src/queue.rs`)

A direct port of `PlayQueue.kt`, generic over the item, immutable-style (`fn start(&self, …) -> Self`), `Serialize`/`Deserialize`. Same fields (`source_name`, `source`, `order`, `position`, `added`, `playing_added`, `shuffle`, `repeat`, `next_uid`) and the same operations: `current`, `history`, `upcoming`, `flat`, `current_index`, `has_next`, `next_where`, `start`, `add`, `move_to`, `remove`, `move_added`, `move_upcoming`, `set_shuffle`, `set_repeat`, `filter_map`. Randomness comes in as `&mut impl rand::Rng` so tests are deterministic. Saved as JSON of `PlayQueue<String>` (track ids) and restored with `filter_map` over the tracks still in the database, like Android.

### Jellyfin endpoints (`lira-jellyfin`)

Every request sends `Authorization: MediaBrowser Client="Lira", Device="<hostname>", DeviceId="<settings.device_id, a UUID made on first run>", Version="<crate version>"[, Token="<token>"]`. Timeouts: 5 s connect, 15 s request (30 s read for downloads).

| Use | Endpoint |
|---|---|
| Find server / reachability | `GET /System/Info/Public` |
| Password sign-in | `POST /Users/AuthenticateByName` |
| Quick Connect | `GET /QuickConnect/Enabled`, `POST /QuickConnect/Initiate`, `GET /QuickConnect/Connect?secret=` (poll every 3 s), `POST /Users/AuthenticateWithQuickConnect` |
| Sign out | `POST /Sessions/Logout` (best effort) |
| Albums, songs, playlists | `GET /Items?userId&includeItemTypes&recursive=true&fields=SortName,DateCreated&enableUserData=true&enableImages=true&imageTypeLimit=1&sortBy=SortName&startIndex&limit[&minDateLastSaved][&ids][&filters=IsFavorite][&mediaTypes=Audio]` |
| Album artists | `GET /Artists/AlbumArtists?userId&…` (same paging and fields) |
| Playlist contents | `GET /Playlists/{id}/Items?userId&startIndex&limit=2000&enableImages=false&enableUserData=false` |
| Stream | `GET /Audio/{id}/stream?static=true` |
| Converted download | `GET /Audio/{id}/stream.{container}?static=false&audioCodec&audioBitRate&maxAudioChannels=2` |
| Cover | `GET /Items/{id}/Images/Primary?tag&maxWidth&maxHeight&quality=90` |
| Play reports | `POST /Sessions/Playing`, `/Sessions/Playing/Progress`, `/Sessions/Playing/Stopped` (positions in ticks: ms × 10 000) |
| Offline plays | `POST /UserPlayedItems/{id}?userId&datePlayed=<UTC ISO>` (404 counts as done) |
| Favourites | `POST` / `DELETE /UserFavoriteItems/{id}?userId` |
| Playlists | `POST /Playlists` (`{Name, Ids, UserId, MediaType: "Audio"}`), `POST /Playlists/{id}/Items?ids&userId` |

Dates from Jellyfin are UTC, sometimes without an offset and with 7 fraction digits; parse them as UTC. The server's clock comes from the `Date` response header (`httpdate`). Mapping rules are those of `ItemMapping.kt` (a track's cover is its own image, else its album's; artist names joined with ", "; video playlists filtered out).

## File Map

- Create `desktop/` with everything below. Workers own only the files their task names.
- Task 1 creates every `.rs` file below as an empty stub, already declared in its `lib.rs`/`mod.rs`, so no later task edits `lira-core/src/lib.rs`, `store/mod.rs`'s module list, `lira-jellyfin/src/lib.rs`, `widget/mod.rs` or `screen/mod.rs` to add a module. Task 3 owns `store/mod.rs`'s code.
- Desktop wiring files (`main.rs`, `app.rs`, `message.rs`, `services.rs`) are edited by Tasks 5, 9, 10, 14, 16, 18, 19, which never run at the same time (see the Task Graph). Tasks 13 and 15 do not touch them; Task 14 wires both.
- Modify `Makefile`: add `desktop`, `desktop-test`, `desktop-run` targets (Task 1).
- Modify `.github/workflows/ci.yml`: add a `desktop` job (Task 1).
- Modify `.github/workflows/release.yml`: add the desktop build and asset (Task 20).
- Modify `README.md`: a "Desktop" section (Task 20).
- Do not touch `shared/`, `app-android/`, `gradle/`, `*.gradle.kts`, `PLAN.md`: the Android app is unaffected by this plan.

```
desktop/
  Cargo.toml  Cargo.lock  rust-toolchain.toml  PLAN.md
  crates/lira-core/src/
    lib.rs  model.rs  server.rs  platform.rs  clock.rs
    address.rs  search.rs  queue.rs  report.rs  history.rs
    session.rs  sync.rs  connectivity.rs  playability.rs
    playback.rs  playlists.rs  favorites.rs
    downloads/{mod.rs, engine.rs, storage.rs, quality.rs, transport.rs}
    store/{mod.rs, accounts.rs, library.rs, library_write.rs, search.rs, downloads.rs, queue.rs, history.rs, settings.rs}
    store/migrations/001_init.sql
  crates/lira-jellyfin/src/
    lib.rs  client.rs  dto.rs  mapping.rs  connect.rs  library.rs  urls.rs  play.rs  edits.rs
  crates/lira-desktop/src/
    main.rs  app.rs  message.rs  services.rs  theme.rs
    secrets.rs  network.rs  mpv.rs  mpris.rs  covers.rs
    widget/{mod.rs, virtual_list.rs, track_row.rs, cover.rs}
    screen/{mod.rs, signin.rs, home.rs, albums.rs, artists.rs, songs.rs, playlists.rs, favourites.rs,
            album.rs, artist.rs, playlist.rs, search.rs, downloads.rs, account.rs}
    player_bar.rs  queue_panel.rs
  packaging/dev.lira.Lira.desktop  packaging/arch/PKGBUILD
```

## Test Strategy

- **Seam:** `lira-core` behaviour through its public API, with fake servers, a fake `AudioBackend`, a fake clock, and an in-memory `Store` (`Store::open_in_memory()`). No libmpv, D-Bus or network in these tests.
- **Ported tests:** every Kotlin test file gets a Rust twin with the same cases: `PlayQueueTest` (28), `PlayReportTrackerTest` (9), `DownloadEngineTest` (9), `LibrarySyncTest` (5), `ServerAddressTest` (6), `PlayReporterTest` (4), `PlayHistoryTest` (4), `PlayabilityTest` (4), `SearchQueryTest` (4). A ported test that fails against the port is a porting bug, not a reason to change the test.
- **New tests:** store queries (wanted downloads, FTS prefix and accent-insensitive search, cascade delete on sign-out, the upsert keeps the FTS row in step), `PlaybackCoordinator` (gapless next preloaded, previous after 3 s restarts, repeat-one reloads the same song, unplayable songs skipped offline, queue saved and restored), Jellyfin client against `wiremock` with JSON fixtures in `crates/lira-jellyfin/tests/fixtures/`.
- **Not tested automatically:** iced views, mpv, MPRIS, keyring, NetworkManager. Each has a manual check in its task.
- **Commands:** `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check`, all from `desktop/` (or `make desktop-test`).

## Task Graph

| # | Task | Blocked by | Parallel | Worker |
|---|---|---|---|---|
| 1 | Workspace scaffold, CI, Makefile | — | no | mechanical |
| 2 | Core basics: models, address, search, quality | 1 | with 3 | mechanical |
| 3 | Store: migration, `Store`, topics, accounts, settings | 1 | with 2 | integration |
| 4 | Jellyfin client base + sign-in + Quick Connect | 2 | with 11 | integration |
| 5 | Session, secret store, app shell, sign-in screen | 3, 4 | no | judgment |
| 6 | Sync port (`LibrarySync`) | 3 | with 4, 8, 11 | integration |
| 7 | Jellyfin `LibrarySource` + mapping | 4, 6 | with 8 | integration |
| 8 | Store library queries + search | 3 | with 6, 7 | integration |
| 9 | Virtual list widget + cover cache | 5 | with 7, 8, 12 | judgment |
| 10 | Library screens + sync wiring | 7, 8, 9 | with 12 | integration |
| 11 | `PlayQueue` port | 2 | with 3–9 | mechanical |
| 12 | Play reporting + coordinator | 8, 11 | with 9, 10 | judgment |
| 13 | mpv backend | 12 | with 15 | judgment |
| 14 | Player bar, queue panel, play actions, stream locator | 10, 13, 15 | no | integration |
| 15 | MPRIS | 12 | with 13 | integration |
| 16 | Connectivity, offline mode, offline plays | 14 | no | integration |
| 17 | Download engine + store queries | 16 | with 19 | integration |
| 18 | Downloads UI + playback from files | 17, 19 | no | integration |
| 19 | Favourites + playlist editing | 16 | with 17 | integration |
| 20 | Packaging + release | 18, 19 | no | mechanical |

"Parallel" claims hold because those tasks write disjoint files (different modules or crates) and the contracts above fix every interface they share.

## PR Shape

Stacked by milestone, each merged to `main` before the next starts; every PR passes `make desktop-test` and leaves a runnable binary.

1. **Scaffold** — Task 1.
2. **Sign-in** — Tasks 2–5.
3. **Library** — Tasks 6–10 (+ 11, which is independent and small, rides along).
4. **Playback** — Tasks 12–15 (Task 12 may start during PR 3 on its own branch; it lands here).
5. **Offline** — Task 16.
6. **Favourites and playlists** — Task 19.
7. **Downloads** — Tasks 17–18 (Task 17 may start beside Task 19; it lands here).
8. **Packaging and release** — Task 20.

The desktop app is not attached to GitHub releases until PR 8, so the Android release flow is unchanged until then. Each PR touches only `desktop/` (plus the Makefile/CI lines in PR 1 and the release workflow in PR 8), so rolling one back never affects Android.

## Tasks

### Task 1: Workspace scaffold, CI, Makefile

**Files:** `desktop/Cargo.toml`, `desktop/rust-toolchain.toml`, `desktop/crates/*/Cargo.toml`, `desktop/crates/*/src/lib.rs|main.rs`, every other `.rs` file in the File Map as an empty stub with its `mod` declaration, `Makefile`, `.github/workflows/ci.yml`, `.gitignore` (add `desktop/target/`).

**Acceptance criteria**
- `make desktop-run` opens an empty iced window titled "Lira".
- `make desktop-test` runs fmt check, clippy and tests, and passes.
- Every module in the File Map exists and is declared; later tasks only fill them.
- CI has a `desktop` job (ubuntu-latest: `apt-get install libmpv-dev libxkbcommon-dev pkg-config`, `dtolnay/rust-toolchain`, `Swatinem/rust-cache`, then the three commands) that passes. Add packages the build asks for; record them in this line.
- Local prerequisite: `mpv` (for `libmpv.so.2`) installed; it is not on the dev machine today.

**Worker profile:** mechanical. Escalate if iced's current version needs a different feature set than the Stack table.

**Steps**
- [ ] Workspace with the three crates and `[workspace.dependencies]` pinning every crate from the Stack table; `lira-desktop` binary named `lira`.
- [ ] Makefile targets run from `desktop/`: `desktop` = `cargo build --release`, `desktop-test` = fmt + clippy + test, `desktop-run` = `cargo run`.
- [ ] Run: `make desktop-test` → passes; `make desktop-run` → window opens.

### Task 2: Core basics

**Files:** `lira-core/src/{model.rs, address.rs, search.rs, downloads/quality.rs, clock.rs}` + tests in each file's `#[cfg(test)]`.

**Acceptance criteria**
- `Artist`, `Album`, `AlbumCredit`, `Track`, `Playlist`, `Session` (without the token), `Account` structs match the schema columns (without `pk`, which never leaves the store).
- `PlayReport` enum (`Started`, `Progress`, `Stopped`, fields as in `PlayReporter.kt`) in `model.rs`.
- `server_address_candidates(input) -> Vec<String>` matches `ServerAddress.kt` (same regex, same candidate order, default port 8096); the 6 `ServerAddressTest` cases pass.
- `fts_match_query(input) -> Option<String>` matches `SearchQuery.kt` (`"word"*` per word, split on non-letters/digits); the 4 `SearchQueryTest` cases pass.
- `DownloadQuality` enum with the same 7 entries, labels, codec, container, bitrate and file extension as `DownloadSettings.kt`.
- `Clock` trait (`now_ms()`) with a system and a fake implementation.

**Worker profile:** mechanical, direct port. Escalate if a Kotlin test relies on JVM regex behaviour Rust's `regex` lacks.

**Steps**
- [ ] Port the Kotlin tests first. Run `cargo test -p lira-core` → fails to compile / fails.
- [ ] Port the functions. Run `cargo test -p lira-core` → passes.

### Task 3: Store foundation

**Files:** `lira-core/src/store/{mod.rs, accounts.rs, settings.rs}`, `store/migrations/001_init.sql`.

**Acceptance criteria**
- `Store::open(path)` and `Store::open_in_memory()` apply migrations, enable WAL and foreign keys.
- `Store::call(|conn| …)` runs on `spawn_blocking`; `Store::changes(topic) -> watch::Receiver<u64>` and `Store::bump(topic)`.
- Accounts: `upsert_account(kind, server, user) -> AccountId`, `account(id)`, `delete_account(id)` (cascades every account table), `update_server_url(id, url)`.
- Settings: `get(key)`, `set(key, value)`, `device_id()` (creates and stores a UUID v4 on first call).

**Worker profile:** integration. Escalate if FTS5 triggers conflict with `ON CONFLICT DO UPDATE`.

**Steps**
- [ ] Tests: migration applies on a fresh DB; deleting an account removes its rows from every table (insert one row into each first); a track upsert (plain SQL `ON CONFLICT (account_id, id) DO UPDATE`) that changes `name` updates `tracks_fts` (search old name → none, new name → hit); after deleting a row and running `VACUUM`, the other rows still match their own FTS rows; `device_id()` is stable across calls.
  - Run: `cargo test -p lira-core store` → fails.
- [ ] Implement. Same command → passes.

### Task 4: Jellyfin client, sign-in, Quick Connect

**Files:** `lira-jellyfin/src/{client.rs, dto.rs, connect.rs}`, `lira-jellyfin/tests/connect.rs`, fixtures.

**Acceptance criteria**
- `JellyfinClient::new(base_url, device: DeviceInfo, token: Option<String>)` builds the auth header from the endpoints section; `set_base_url`, `set_token`.
- `find_server(input) -> ServerLookup { Found(ServerInfo) | InvalidAddress | NotFound }` tries `server_address_candidates` in order.
- `sign_in(server, user, password) -> SignInResult { Success(Session, token) | InvalidCredentials | Unreachable | Failed(String) }`: 401/403 → `InvalidCredentials`; connect error → `Unreachable`.
- `quick_connect(server) -> impl Stream<Item = QuickConnectState { Waiting(code) | Done(SignInResult) }>` polling every 3 s.
- `quick_connect_enabled(server) -> bool` (false on any error). `sign_out()` best effort.

**Worker profile:** integration. Escalate if the server's JSON differs from the fixtures (record a real response and add it as a fixture).

**Steps**
- [ ] `wiremock` tests: https candidate fails then http succeeds → `Found` with the http URL; 401 → `InvalidCredentials`; Quick Connect waits twice then authenticates → `Waiting(code)` then `Done(Success)`; request carries the exact `Authorization` header.
  - Run: `cargo test -p lira-jellyfin` → fails.
- [ ] Implement. Same command → passes.

### Task 5: Session, secrets, app shell, sign-in screen

**Files:** `lira-core/src/{session.rs, platform.rs}`, `lira-desktop/src/{main.rs, app.rs, message.rs, services.rs, theme.rs, secrets.rs, screen/mod.rs, screen/signin.rs, screen/account.rs}`.

**Acceptance criteria**
- `SessionManager` (core): `account() -> watch::Receiver<Option<Account>>`, `restore()`, `signed_in(server, session, token)`, `sign_out()` (server logout, clear secret, delete account rows, files removed by later tasks via a sign-out hook list), `move_server(input) -> ServerMove { Moved | InvalidAddress | NotFound | DifferentServer }` like Android's.
- `secrets.rs`: `keyring` entry `service="lira", user="<account id>"`; on a "no Secret Service" error, a JSON file `~/.local/share/lira/secrets.json` with mode 0600, and `SecretStore::is_fallback()` true so the Account screen can say "Session stored in a plain file (no keyring found)".
- App: iced `application` with `Message` tree per screen; signed out → sign-in screen (address → password or Quick Connect code), signed in → shell with sidebar and an empty content area, plus the Account screen (server, user, change address, sign out).
- Theme: dark and light iced palettes following the system preference via the XDG portal `color-scheme` setting (read once at start; default dark), accent colour fixed in `theme.rs`.

**Worker profile:** judgment: sets the UI architecture (message routing, how screens get services, how watch channels become subscriptions) that every later screen copies.

**Steps**
- [ ] Core tests for `SessionManager` with a fake secret store and an in-memory store: restore with token → account emitted; restore without token → none and the stale account row is kept for next sign-in; sign out → rows gone, secret cleared.
  - Run: `cargo test -p lira-core session` → fails, then passes after implementation.
- [ ] Manual check against the real server: sign in with password, quit, reopen (still signed in), sign out, sign in with Quick Connect; repeat with the keyring daemon stopped (fallback file appears, mode 0600).

### Task 6: Sync port

**Files:** `lira-core/src/{server.rs, sync.rs}`, `lira-core/src/store/library_write.rs` (upserts, deletes, id lists, favourites, playlist items, sync state).

**Acceptance criteria**
- `server.rs` holds the traits exactly as in Contracts.
- `LibrarySync::sync(account) -> bool` and `status() -> watch::Receiver<SyncStatus { Idle | Running { first_sync, kind, done, total } | Failed(String) }>`, same algorithm as `LibrarySync.kt`: pages of 500, 5-minute overlap, artists always full, weekly reconcile (delete missing, fetch unknown in chunks of 200), missing album artists fetched, playlist items replaced, favourite flags set, `changes_since` from server time. Calls during a running sync wait for it (`tokio::sync::Mutex`).
- `SyncRunner`: sync at start, every 6 hours, and on demand; `on_synced` callbacks.
- The 5 `LibrarySyncTest` cases pass against a fake `LibrarySource`.

**Worker profile:** integration, direct port.

**Steps**
- [ ] Port tests → fail; port code → `cargo test -p lira-core sync` passes.

### Task 7: Jellyfin library source

**Files:** `lira-jellyfin/src/{library.rs, mapping.rs, urls.rs}`, tests + fixtures.

**Acceptance criteria**
- `JellyfinLibrarySource` implements `LibrarySource` with the endpoints table; `items` reads `TotalRecordCount` and the `Date` header.
- `mapping.rs` follows `ItemMapping.kt` exactly (ticks → ms ÷ 10 000; cover fallback to album; `artist_names` falls back to `AlbumArtist`; sort name falls back to name).
- `urls.rs`: `stream_url(id)`, `download_url(id, quality)`, `cover_url(id, tag, size)`, `auth_headers()` (full `Authorization`, for reqwest), `stream_headers()` (only `X-Emby-Token`, for mpv).

**Worker profile:** integration.

**Steps**
- [ ] Fixture-based tests: a track with only an album image maps to the album's cover; a video playlist is dropped; `minDateLastSaved` is sent as UTC ISO; `Date` header parsed. Run `cargo test -p lira-jellyfin` → fail, then pass.

### Task 8: Library queries and search

**Files:** `lira-core/src/store/{library.rs, search.rs}` (read side only; tests insert rows with plain SQL so they don't wait for Task 6).

**Acceptance criteria**
- Counted, offset/limit queries for artists, albums, tracks (each with `favorites_only`, `downloaded_only`), playlists (`downloaded_only`), playlist tracks; `count_*` for each list so the virtual list knows its height.
- Details: album + tracks (disc, track order) + credited artists; artist + albums + tracks; playlist + tracks (with repeats, in position order).
- Home: recently added albums, favourite albums, playlists (limit 20 each).
- `search(account, input) -> SearchResults { artists, albums, tracks }` with `fts_match_query`, 20 per kind, ordered by rank.
- `downloaded_only` uses the `downloads` table (`state='done'`); returns nothing useful until Task 17 fills it, which is fine.

**Worker profile:** integration.

**Steps**
- [ ] Tests: "beat ab" finds "Abbey Road" by "The Beatles"; "cafe" finds "Café"; offset paging is stable under `sort_name` ties (add `id` as tiebreak); favourites filter. Run `cargo test -p lira-core store` → fail, then pass.

### Task 9: Virtual list and covers

**Files:** `lira-desktop/src/widget/{virtual_list.rs, track_row.rs, cover.rs}`, `lira-desktop/src/covers.rs`.

**Acceptance criteria**
- `VirtualList`: given `total`, fixed `row_height`, a page cache (`BTreeMap<page, Vec<Row>>`, 200 rows a page) and a `view_row` function, renders only visible rows between two spacers inside a `scrollable`, and emits `LoadPage(n)` for missing visible pages (one page of lookahead). Grid mode lays out N columns from the available width (`responsive`) for albums.
- Scrolling a 30 000-row list stays smooth (no frame over 16 ms in a release build on the user's machine) and memory stays flat after scrolling top to bottom twice (pages beyond ±5 of the viewport are dropped).
- `CoverCache`: key `(item_id, tag, size)`; memory LRU of 400 `image::Handle`s; disk cache `~/.cache/lira/covers/<item>-<tag>-<size>.jpg`; downloaded covers (Task 18) checked first; at most 6 fetches at once; placeholder while loading.
- `TrackRow` takes `playable: bool` and `download_state: Option<DownloadState>` as parameters (as Android's rows do).

**Worker profile:** judgment: iced has no built-in virtual list; the widget's design decides scrolling performance for the whole app.

**Steps**
- [ ] Build a throwaway 30 000-row demo screen behind `--demo-list`; measure with `cargo run --release -- --demo-list`. Remove the flag once Task 10 uses the widget.

### Task 10: Library screens

**Files:** `lira-desktop/src/screen/{home, albums, artists, songs, playlists, favourites, album, artist, playlist, search}.rs`, sidebar in `app.rs`.

**Acceptance criteria**
- Every sidebar entry shows its list; album/artist/playlist pages open from rows; search shows artists, albums, songs as you type (debounced 150 ms).
- First sync shows a progress bar with the kind and counts; "Sync now" on the Account screen and F5; sync errors show as a one-line banner.
- Screens re-query when the `Library` topic bumps.
- Idle memory with the real library loaded is written down in this file (target: under 150 MB RSS; if over, try iced's tiny-skia-only renderer and record both).

**Worker profile:** integration: follows the patterns fixed in Tasks 5 and 9.

**Steps**
- [ ] Manual check against the real server: first sync time, scroll Songs top to bottom, open an album, search with and without accents, quit mid-sync and reopen (sync resumes).

### Task 11: PlayQueue port

**Files:** `lira-core/src/queue.rs`.

**Acceptance criteria:** the queue section of Contracts; the 28 `PlayQueueTest` cases pass with a seeded RNG (`rand::rngs::StdRng::seed_from_u64`). Exact shuffle orders may differ from Kotlin's; tests that assert a specific order compare against the Rust RNG's output, and tests that assert properties (current kept, every song once) stay as they are.

**Worker profile:** mechanical, direct port. Escalate if a Kotlin test cannot be expressed without a specific RNG sequence.

**Steps**
- [ ] Port tests → fail; port code → `cargo test -p lira-core queue` passes.

### Task 12: Play reporting and playback coordinator

**Files:** `lira-core/src/{report.rs, history.rs, playback.rs, playability.rs}`, `lira-core/src/store/{queue.rs, history.rs}`, `lira-jellyfin/src/play.rs`.

**Acceptance criteria**
- `report.rs`: `PlayReportTracker` and `PlayReporter` ported (`Started`/`Progress` every 10 s/`Stopped`, 90 % rule); the 9 + 4 tests pass. `history.rs`: `PlayHistory` ported, 4 tests pass. `play.rs` implements both servers.
- `PlaybackCoordinator::spawn(backend, events: mpsc::UnboundedReceiver<BackendEvent>, deps: CoordinatorDeps) -> PlaybackHandle` running one task; `CoordinatorDeps { locator, store, reporter, clock }` is a struct so Task 16 adds `history` and a playability input without changing the signature; `PlaybackHandle` methods mirror `PlaybackController.kt` (`play(tracks, start_index, source_name)`, `shuffle`, `add_to_queue`, `skip_to(uid)`, `toggle_play_pause`, `next`, `previous`, `seek(ms)`, `toggle_shuffle`, `cycle_repeat`, `remove(uid)`, `move_added`, `move_upcoming`, `set_volume`, `set_replay_gain`) and `state() -> watch::Receiver<PlaybackState>` (now playing, position, duration, paused, queue snapshot for the panel).
- Rules: `previous` past 3 s restarts the song; after every queue change the backend's `next` is recomputed (repeat-one → same song; repeat-all wraps); every `load`/`set_next` gets a fresh `EntryToken` mapped to its queue entry uid; `AdvancedToNext { token }` moves the queue to that token's entry (`move_to(uid)`) without reloading, then recomputes `next`; events with an unknown token are dropped; position saved every 5 s and on pause; queue restored at start (paused).
- `playability.rs`: ported, 4 tests pass (offline-playable set from downloads; `playable_slice`).

**Worker profile:** judgment: the coordinator's state machine (keeping mpv's 2-item playlist in step with the app queue) is the riskiest logic in the app.

**Steps**
- [ ] Coordinator tests with a recording fake backend: play an album → `load(song 0, next = song 1)`; `AdvancedToNext` → queue current is song 1 and `set_next(song 2)`; add to queue while playing → `set_next(added song)`; repeat-one → `set_next(current)`; previous at 5 s → `seek(0)`, at 1 s → `load(previous)`; restore after restart → same song, same position, paused; locator returns `None` for song 1 → `next` skips to song 2; race: playing song 0 with song 1 preloaded, add song X (→ `set_next(X)`), then a late `AdvancedToNext(token of song 1)` → queue current is song 1, X is still next in queue, and `set_next(X)` is sent again; `Position` with a stale token is ignored.
  - Run: `cargo test -p lira-core playback` → fails, then passes.

### Task 13: mpv backend

**Files:** `lira-desktop/src/mpv.rs`.

**Acceptance criteria**
- `MpvBackend::new(events: mpsc::UnboundedSender<BackendEvent>)` implements `AudioBackend`; one thread owns the `libmpv2::Mpv` handle, takes commands over a channel and sends `BackendEvent`s back. Commands and mpv events are handled on that one thread in order, so a `set_next` that arrives after mpv advanced appends after the new current entry.
- Options: `vid=no`, `audio-display=no`, `ytdl=no`, `idle=yes`, `gapless-audio=weak`, `cache=yes`, `demuxer-max-bytes=64MiB`, `audio-client-name=lira`, `replaygain=<setting>`, `replaygain-clip=no`.
- Loads go through `mpv_command_node` with named arguments (`{name: "loadfile", url, flags: "replace"|"append", options: {"http-header-fields": "X-Emby-Token: …"}}`), not the positional string form, whose `index` argument exists only from mpv 0.38 (Ubuntu 24.04 has 0.37). Per-file options, so a token change applies to the next load.
- The thread keeps a map from mpv `playlist_entry_id` to `EntryToken` and puts the token on every event.
- Observes `time-pos` (sent at most 4×/s), `duration`, `pause`, `playlist-pos`; `end-file` with `reason=error` → `Failed`, with `reason=eof` and no next → `Ended`; `playlist-pos` moving to the preloaded entry → `AdvancedToNext { token }`, then the played entry is removed so the playlist stays at 2 items.
- At start, reads `mpv-version`; below the minimum that `libmpv2` supports, it logs and shows "mpv X or newer is needed" instead of crashing.

**Worker profile:** judgment: the thread's ordering of commands and events is what makes the token scheme correct. Escalate if `libmpv2` does not support the installed mpv's API version.

**Steps**
- [ ] Manual check: a gapless album (live or classical) has no gap; ReplayGain album vs off differs audibly on a loud/quiet pair; seek; a FLAC, an Opus and an MP3 play.

### Task 14: Player bar, queue panel, play actions

**Files:** `lira-desktop/src/{player_bar.rs, queue_panel.rs, services.rs, app.rs, message.rs, main.rs}`, play/shuffle/add-to-queue actions in the screens from Task 10.

**Acceptance criteria**
- `services.rs` wires the coordinator, `MpvBackend` (Task 13) and `mpris::spawn` (Task 15), and holds a stream-only `Locator`: `Location::Stream` from `urls.rs` (Task 7) with the `X-Emby-Token` header; Task 18 extends it with files.
- Player bar: cover, title, artists (click → album), previous/play-pause/next, seek slider with times, shuffle, repeat (off/all/one), volume (persisted in settings), queue toggle.
- Queue panel: "Now playing", "Next in queue", "Next from: <source>"; each row has play, move up/down, remove; Delete removes the selected row, Alt+Up/Down moves it.
- Tapping a song plays its album or playlist from it; in Songs and Favourites, that song and the next 499; in Search, only that song (as Android). Play and Shuffle buttons on album and playlist pages. "Add to queue" in every song's context menu (right click).
- Keyboard shortcuts from Architecture.

**Worker profile:** integration.

**Steps**
- [ ] Manual check: the Android queue test list from `../PLAN.md` milestone 4 (reorder and remove while playing, shuffle on/off mid-album, repeat one/all, quit and reopen restores queue and position).

### Task 15: MPRIS

**Files:** `lira-desktop/src/mpris.rs`.

**Acceptance criteria**
- Entry point `mpris::spawn(handle: PlaybackHandle, art: impl Fn(&Track) -> Option<PathBuf>) -> anyhow::Result<()>`; Task 14 calls it. This task edits no other file.
- Bus name `org.mpris.MediaPlayer2.lira`; `Identity` "Lira", `DesktopEntry` "dev.lira.Lira".
- Player: PlayPause, Play, Pause, Next, Previous, Seek, SetPosition, Stop (= pause), LoopStatus (None/Playlist/Track ↔ repeat), Shuffle, Volume; metadata `mpris:trackid` (`/dev/lira/track/<uid>`), `xesam:title`, `xesam:artist`, `xesam:album`, `mpris:length`, `mpris:artUrl` (cached cover file path as `file://`, written by `CoverCache`).
- `Seeked` signal after seeks.

**Worker profile:** integration.

**Steps**
- [ ] Manual check: `playerctl metadata`, `playerctl play-pause|next|previous|position 30`, keyboard media keys, desktop widget shows cover.

### Task 16: Connectivity, offline mode, offline plays

**Files:** `lira-core/src/connectivity.rs`, `lira-jellyfin/src/connect.rs` (`JellyfinReachability`), `lira-desktop/src/network.rs`, offline UI bits in screens and `player_bar.rs`, wiring in `services.rs`.

**Acceptance criteria**
- `JellyfinReachability` implements `ServerReachability` (`GET /System/Info/Public`, 8 s timeout, false on any error); `Connectivity` gets `mark_reachable()` for requests that just succeeded, as Android's.
- `Connectivity` ported from `Connectivity.kt`: online = network connected and the server's last check didn't fail; checks on network up, sync failure and song-load failure; retries at 15 s doubling to 2 min.
- `network.rs`: NetworkManager `Connectivity` property (`4` = full) and `PrimaryConnectionType` (`802-11-wireless` = Wi-Fi), watched through property-changed signals; without NetworkManager, connected = true, Wi-Fi = unknown.
- Offline: non-downloaded songs greyed and not playable or queueable; an "Offline" strip above the player bar; playing a collection offline queues only downloaded songs; a song that fails to load while offline skips to the next playable song; library "Downloaded" toggle on every list screen.
- Offline plays: a play past 90 % whose stop report fails is stored in `pending_plays` and sent oldest first when the server is reachable and after each sync (`PlayHistoryUploader`).

**Worker profile:** integration.

**Steps**
- [ ] Port connectivity logic with a fake monitor and fake reachability; test "server down → offline; network down → offline; recheck succeeds → online".
- [ ] Manual check: Android milestone 6 list, with "airplane mode" = `nmcli networking off` and "server down" = firewall rule or stopped server.

### Task 17: Download engine and store queries

**Files:** `lira-core/src/downloads/{mod.rs, engine.rs, storage.rs, transport.rs}`, `lira-core/src/store/downloads.rs`.

**Acceptance criteria**
- Store: the `WANTED` and `PROGRESS` queries from `DownloadDao.kt` translated to the new schema; `add_collection`, `remove_collection`, `reconcile` (queue wanted songs not yet present, delete unwanted rows and their files), `next_queued`, `mark_downloading`, `mark_done`, `mark_failed`, `reset_interrupted`, `requeue_retryable`, `summary`, `failed`, `collections`, `cover_keys`, `states`.
- Engine ported from `DownloadEngine.kt`: 3 parallel, `.part` + HTTP Range resume, size check, `fsync`, rename, 8 failed attempts max (progress resets the count), 404 not retried, covers after songs. Transport with `reqwest` (`Accept-Encoding: identity`, 30 s read timeout). The 9 `DownloadEngineTest` cases pass against a fake transport and a `tempfile` dir.
- `Downloads` service: runs the engine when there is work and the network allows it (Wi-Fi-only setting via `NetworkMonitor::on_wifi`); retries with growing waits (30 s doubling to 30 min) while `RetryLater`; reconciles after every sync; start-up check (done songs with a missing or wrong-size file are queued again; files and covers that belong to nothing are deleted); sign-out deletes the account's folder.
- Storage: `~/.local/share/lira/downloads/<account id>/<track id>.<quality ext>`, covers in `…/covers/<item>-<tag>.jpg`; `free_bytes()` via `statvfs`.

**Worker profile:** integration, direct port.

**Steps**
- [ ] Port tests + new store tests (a song in two downloaded collections survives removing one; a playlist losing a song on sync makes it unwanted). Run `cargo test -p lira-core downloads` → fail, then pass.

### Task 18: Downloads UI and playback from files

**Files:** `lira-desktop/src/screen/downloads.rs`, download buttons in album/playlist/favourites screens, `TrackRow` marks, `Locator` implementation in `services.rs`, `CoverCache` local lookup.

**Acceptance criteria**
- Download toggle with progress on album, playlist and Favourites pages; a download mark on every song row.
- Downloads screen: space used and free, songs downloading now with progress, waiting count, failed songs with reasons and Retry, downloaded collections (remove each), quality setting (applies to new downloads), Wi-Fi only, Remove all.
- Locator (extends Task 14's): downloaded file if present on disk, else stream while online, else `None`.

**Worker profile:** integration.

**Steps**
- [ ] Manual check: Android milestone 5 list (unplug network mid-download, quit mid-download, each converted quality plays and seeks, playlist changed on the server then synced, removing a collection that shares songs); a converted Opus download keeps ReplayGain (compare loudness with the streamed original, ReplayGain on). If the tags are lost, write it down here as a known limit.

### Task 19: Favourites and playlist editing

**Files:** `lira-core/src/{favorites.rs, playlists.rs}`, `lira-core/src/store/library_write.rs` (favourite flag, playlist append), `lira-jellyfin/src/edits.rs`, heart buttons and "Add to playlist" menu in the desktop screens.

**Acceptance criteria**
- Heart on song rows, album and artist pages, and the player bar: calls the server, then updates `is_favorite` locally (bumping `Library`), so Favourites and the downloaded Favourites collection follow at once; on failure, the heart reverts and a banner shows the reason. Disabled while offline.
- "Add to playlist" (context menu, album/playlist pages, queue panel's "Save queue as playlist"): pick a playlist or create a new one; `PlaylistEditor` ported from `../shared/src/commonMain/kotlin/dev/lira/library/PlaylistEditor.kt` (create, add, then append locally).

**Worker profile:** integration.

**Steps**
- [ ] Core tests with fake servers: favourite on → local flag set; server error → flag unchanged and error returned; create playlist → row and items stored locally.
- [ ] Manual check: favourite a song on desktop, sync on Android, the song shows as favourite there.

### Task 20: Packaging and release

**Files:** `desktop/packaging/dev.lira.Lira.desktop`, `desktop/packaging/arch/PKGBUILD`, `.github/workflows/release.yml`, `README.md`.

**Acceptance criteria**
- `.desktop` file (`Exec=lira`, `Icon=dev.lira.Lira`, `Categories=AudioVideo;Audio;Player;`, `StartupWMClass=lira`); the window sets the same app id (Wayland) and WM class (X11).
- `PKGBUILD` (`lira-desktop-git`): `depends=(mpv libxkbcommon fontconfig)`, `optdepends=(vulkan-icd-loader)` (without it iced falls back to tiny-skia), `makedepends=(cargo)`, installs the binary, the desktop file and `art/icon.png` as `dev.lira.Lira.png` (256 px).
- Release workflow: a second job builds `cargo build --release --locked` on ubuntu-latest and uploads `lira-desktop-<version>-x86_64-linux.tar.gz` (`<version>` from `crates/lira-desktop/Cargo.toml`) (binary, desktop file, icon) to the same GitHub Release as the APK.
- README: build, run and install instructions.

**Worker profile:** mechanical.

**Steps**
- [ ] `makepkg -si` in `desktop/packaging/arch/` installs; Lira shows in the app launcher with its icon; the release job produces the tarball on a test tag.

## Final Verification

- `make desktop-test` passes (fmt, clippy with `-D warnings`, all tests).
- `make test` still passes (Android untouched).
- Manual run against the real server through every task's manual check, in one session: sign in, first sync, browse, search, play an album gaplessly, use media keys, queue edits, download a playlist, go offline, play offline, come back online (plays reported), favourite a song, add it to a playlist, quit and reopen.
- Idle RSS with the library loaded is recorded in this file next to Task 10.

## Execution Gate

- Test strategy: inline above (seams, ported suites, new tests, manual checks).
- PR boundary: inline above (8 stacked milestone PRs, desktop-only file scopes).
- Plan review: run 2026-12-24 (`desktop/PLAN-REVIEW.md`); its Important findings are applied above.
