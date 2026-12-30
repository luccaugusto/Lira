# Local Files Design

Status: approved, 2026-12-29

## Goal

Let the desktop app play music files from folders on disk, with or without a Jellyfin account.
The local library is browsed in its own sidebar section. The play queue is one queue that mixes local and
Jellyfin tracks. Local playlists may hold tracks from both sources. Lira stays a player only: it never
writes tags, never uploads to Jellyfin and never de-duplicates.

## Decisions

- Where local files appear: a "Local files" sidebar section. Local tracks, albums and artists appear only there.
- Without Jellyfin: the sign-in screen offers "Use local files only". A server can be added later from Account.
- Queue: one global queue of `(account, track)` entries. It replaces the per-account saved queue.
- Local playlists and favourites: stored only in SQLite. They show in the existing Playlists and Favourites
  sections with a "Local" badge.
- Local playlist content: local and Jellyfin tracks.
- Jellyfin playlist content: Jellyfin tracks only. Adding a local track to a Jellyfin playlist first shows a
  warning, then makes a local copy "<name> (local)" with all the playlist's items plus the new track. The
  Jellyfin playlist is not changed.
- Search: the main search stays Jellyfin-only. The Local files section has its own search over local tracks.
- Track identity: a hash of the absolute file path. A renamed or moved file is a new track and loses its
  favourite flag and playlist memberships. This is accepted.
- Covers: art embedded in the file first, else an image file in the track's folder (`cover`, `folder`,
  `front`, `album`; `.jpg`/`.jpeg`/`.png`).
- Formats: what mpv plays and the tag reader reads (mp3, flac, ogg/opus, m4a/aac, wav, aiff, wv, ape).
- Scanning: at startup and when the user clicks "Rescan". No file watching.
- Platform: Linux only, like the rest of the desktop app.

## Behavior

- Sidebar: a new "Local files" entry, shown always. With no folders it shows an empty state with "Add folder".
- Local files section tabs:
  - Albums, Artists, Songs: the same screens as for Jellyfin, filtered to the local account.
  - Folders: the added root folders, each expandable into its sub-folders (built from scanned file paths, not
    a live file-system read). A row plays or queues every track under it. This tab also holds Add folder,
    Remove folder and Rescan, and shows scan progress and the count of unreadable files.
- Removing a folder deletes its tracks from the library. Playlist items that point at them stay, shown as
  missing, so re-adding the folder restores them.
- A file that is gone at play time is skipped like an unplayable track, and the next rescan removes it.
- Jellyfin tracks in a local playlist or in the queue are greyed out when they cannot play: offline and not
  downloaded, or their account is not the signed-in one.
- Local tracks are always playable, online or offline. They are never downloaded and never reported to
  Jellyfin as plays.
- Favouriting a local track sets the flag locally only. Favourites lists Jellyfin favourites (server-backed,
  as today) and local favourites (badge "Local").
- Signing out of Jellyfin keeps the local library, local playlists and the queue. Jellyfin entries in the
  queue become unplayable.

## Technical Approach

Chosen: local tracks live in the existing library tables under one fixed `local` account row.

Alternatives rejected:

- Separate `local_*` tables: needs a second set of store queries, FTS tables and screens.
- Globally prefixed IDs with no `account_id`: rewrites every table key and store query for no user-visible gain.

Pieces:

- `lira-core`
  - Migration `002_local.sql` (see Interfaces).
  - `local/` module:
    - `LocalLibrary`: folder CRUD and scan.
    - `Scanner`: walks roots, reads tags with `lofty`, extracts covers, upserts through the existing `Store`
      writes in one transaction per folder. Incremental: skips files whose `(size, mtime)` match the stored row.
      Deletes rows of files no longer found.
  - IDs: track = hex of `blake3(absolute path)` truncated to 32 chars. Album = hash of
    `(album artist, album name)`. Artist = hash of the normalised name. All account-scoped.
  - Track identity: a new `TrackRef { account: AccountId, id: String }`.
    - `PlayQueue<TrackRef>`-backed queue in the coordinator; `Track` values loaded by ref.
    - `queue_state` becomes one global row.
  - `PlaybackCoordinator` no longer bound to one account. Plays of local tracks skip play reporting and
    `pending_plays`.
  - `CompositeLocator`: dispatches on the track's account kind.
    - `Local` → `Location::File(path)`.
    - `Jellyfin` → the existing `SongLocator` if the account is the signed-in one, else `None`.
  - `Playability`: takes `TrackRef`; local refs are always playable.
  - Favourites: a local-account branch that writes the flag in SQLite only.
  - Playlists: local playlists are owned by the local account. A `LocalPlaylists` service does create,
    rename, delete, add, remove and copy-from-Jellyfin in SQLite only.
- `lira-desktop`
  - `Section::Local` with a sub-tab state; Folders screen; folder picker via `rfd` (XDG portal).
  - Sign-in screen: "Use local files only" button. `SessionManager` allows no Jellyfin account.
  - Cover loading: local covers come from the cover cache by `image_tag`, with no HTTP.
  - Playlist picker: when the target is a Jellyfin playlist and the selection holds a local track, show the
    copy warning, then create the local copy.
  - "Local" badge on playlist and favourite rows.
  - Scan runs on a background task at startup and on Rescan; the UI receives progress messages.

## Interfaces and Data

Migration `002_local.sql`:

- Insert the fixed local account: `kind = 'local'`, empty server and user fields.
- `local_folders (id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE, added_at INTEGER NOT NULL)`.
- `local_files (track_id TEXT PRIMARY KEY, folder_id INTEGER NOT NULL REFERENCES local_folders(id) ON DELETE CASCADE,
  path TEXT NOT NULL UNIQUE, size_bytes INTEGER NOT NULL, mtime INTEGER NOT NULL)`. Track rows for removed files are
  deleted by the scanner/folder removal in the same transaction.
- `playlist_items`: add nullable `item_account_id INTEGER`, backfilled from `account_id`. Jellyfin playlists
  always have `item_account_id = account_id`.
- `queue_state`: replaced by a single-row table (`id = 1`) whose `queue_json` holds `TrackRef`s. Existing
  per-account queues are dropped (the app is pre-release).
- New setting keys: none needed; folders live in `local_folders`.

Covers: written to `~/.cache/lira/local-covers/<blake3 of image bytes>.<ext>`. Track and album
`image_tag` hold that hash; `image_item_id` is unused for local rows.

New dependencies: `lofty` (tags and embedded art), `blake3` (IDs, cover names), `rfd` (folder picker), `walkdir`.

## Edge Cases and Failure Modes

- Unreadable or tagless file: still a track. Title = file stem, artist "Unknown artist", no album.
- Missing album artist: falls back to the first track artist.
- Same album name by different artists: separate albums (album ID includes the album artist).
- A root folder that no longer exists or is unreadable at scan: keep its tracks, mark the folder as unavailable
  in the Folders tab, do not delete rows.
- Nested roots (adding a folder inside an existing root): rejected with a message.
- Symlink loops: `walkdir` with `follow_links(false)`.
- Very large libraries: scan is incremental and off the UI thread; writes are batched per folder.
- Queue restored at startup with refs to tracks that no longer exist: those entries are dropped.
- Jellyfin sign-out deletes that account's rows: local playlists show its items as "Unavailable song"; the live
  queue keeps them as unplayable until restart.

## Verification

- Core unit tests (in-memory SQLite, temp dirs with small fixture audio files):
  - Scanner: new, changed, unchanged and deleted files; tag fallbacks; cover from tags vs folder image.
  - IDs stable for the same path; album grouping by album artist.
  - Folder removal deletes tracks, keeps playlist items.
  - `CompositeLocator` and `Playability` across local, signed-in Jellyfin and other-account refs, online
    and offline.
  - Global queue save and restore with mixed refs.
  - Copy-on-add of a Jellyfin playlist.
  - Migration 002 on a database created by 001.
- Manual checks:
  - Fresh start with local only.
  - Mixed queue with gapless playback across a local-to-Jellyfin boundary.
  - Offline playback of local tracks.
  - MPRIS metadata and cover for local tracks.
  - Rescan after renaming a file.

## Out of Scope

- Uploading to Jellyfin, de-duplicating local and server tracks.
- Editing tags or writing playlists to `.m3u` files.
- Live file watching.
- Local tracks in the main search, Home, or Jellyfin sections.
- Android.
