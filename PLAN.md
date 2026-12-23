# Lira — Plan

An Android music client for Jellyfin that behaves like Spotify: the same queue, plain shuffle, and reliable downloads with an offline mode that actually works. A desktop version may come much later, so nothing here should rule it out.

## Context

- The server can be reached from anywhere, so a single server URL is enough. A second, local-network URL with automatic fallback is a later nice-to-have.
- The library is 148 albums today and will grow into the thousands (tens of thousands of songs).
- The server has about 20 Jellyfin users. Each person runs the app on their own phone with their own account.
- Target phone: Poco X8 Pro (HyperOS, which kills background apps aggressively).

## Stack

| Concern | Choice |
|---|---|
| Language | Kotlin, Kotlin Multiplatform project with only the Android target turned on |
| UI | Compose Multiplatform (Material 3) |
| Playback | Media3 `ExoPlayer` + `MediaSessionService` |
| Jellyfin API | `jellyfin-sdk-kotlin` (Ktor) |
| Database | Room (KMP) with full-text search for local search |
| Lists | Paging 3 (lists are loaded in pages from the database, so huge libraries stay fast) |
| Background work | WorkManager (foreground workers for downloads) |
| Dependency injection | Koin |
| Images | Coil 3 (multiplatform) |
| minSdk / targetSdk | 26 / latest |

**For a future desktop version:** nothing under `shared/` may import `android.*`. Only the player service, the WorkManager workers and the Activity are Android-specific. On desktop the player would be replaced with mpv or VLCJ.

## Architecture

```
app-android/          MediaSessionService, ExoPlayer adapter, WorkManager workers, Activity
shared/
  data/jellyfin       API client, auth, reachability check
  data/db             Room: servers, users, artists, albums, tracks, playlists,
                      downloads, queue, pending play reports
  sync/               incremental library sync from server to database
  playback/           queue model, shuffle, repeat (pure Kotlin, unit-tested)
  downloads/          download engine, state machine, storage
  ui/                 Compose screens
```

**Offline-first rule:** the UI only ever reads from the database. The network only fills the database. When the server can't be reached, every screen still works, songs that aren't downloaded are greyed out, and a "Downloaded" filter shows only what can be played. There is no separate offline mode to switch into.

**Each account's data is kept separate:** all data is stored per server and per user, because favourites, playlists and play history differ between users. Signing out deletes that account's data. Switching between several accounts on one phone is supported by this layout but is not a goal for version 1.

## Library sync

- **First run:** load every artist, album, song and playlist into the database, in pages of about 500 items, with a progress bar.
- **After that:** only fetch what changed since the last sync (Jellyfin's `MinDateLastSaved` filter). This runs when the app starts, when you pull to refresh, and every few hours in the background.
- **Deletions:** a weekly lightweight check of the server's item list removes anything that was deleted on the server.
- Search runs on the local full-text index, so it also works offline. When online it can fall back to searching the server.

## Queue (same as Spotify)

The queue has two parts:
- **Next in queue:** songs you added with "Add to queue". They play first, in the order you added them, and are never shuffled.
- **Next from: <album or playlist>:** the rest of whatever you started playing.

Rules:
- Starting a new album or playlist replaces the "Next from" part but keeps the songs you added.
- You can drag to reorder and swipe to remove.
- Previous restarts the current song if it's past 3 seconds; otherwise it goes to the previous song.
- Repeat cycles through off, all, and one.
- The queue and playback position are saved and restored after a restart or a crash.

**Shuffle:**
- Turning shuffle on keeps the current song playing and randomly reorders the rest (plain Fisher-Yates).
- Turning it off goes back to the original order, continuing from the current song.
- Starting something with shuffle already on picks a random first song.

The app owns this queue. ExoPlayer only receives a flat, ordered list of songs, rebuilt whenever the queue changes. ExoPlayer's own shuffle is never used.

## Downloads

- **You download albums, playlists or Favourites as collections.** A downloaded playlist keeps itself in sync, so new songs on the server get downloaded and removed songs get cleaned up. One song can belong to several downloaded collections; its file is deleted only when no downloaded collection includes it anymore.
- **Each song tracks its own state:** `QUEUED → DOWNLOADING → DONE | FAILED(reason)`, stored in the database.
- **Built to survive power cuts:**
  - files download in pieces and resume where they stopped (HTTP Range requests);
  - each file is written to `*.part` and renamed only once its size is checked;
  - failures are retried automatically, waiting longer each time;
  - downloads only run when there's a network connection, with an optional Wi-Fi-only setting;
  - 3 downloads run at a time, inside a foreground worker.
- **Check on every app start:** the database is compared with the files on disk. Missing files are queued again, and leftover files that don't belong to anything are deleted.
- **Cover art and metadata** are downloaded together with the songs.
- **Quality:** the original file, or a smaller version converted by the server (Opus or AAC at 128, 192 or 320 kbps). One global setting.
- **Storage:** files go in the app's own storage folder (`getExternalFilesDir`), so no permissions are needed. Picking an SD card is almost free to add later (`getExternalFilesDirs`) but is deferred; the Poco X8 Pro probably has no SD card slot anyway.
- **Streaming cache:** separate from downloads, recently streamed songs are cached (Media3 `SimpleCache`, about 500 MB with the least-recently-used songs dropped first), so a short connection drop doesn't stop the music.
- **Offline play history:** plays are recorded locally and sent to Jellyfin when the server is reachable again.

## Keeping HyperOS from killing the app

- Playback runs in a `MediaSessionService` foreground service, and downloads run as WorkManager foreground workers.
- The first time you start a download, the app asks you to turn off battery optimisation for it and links to HyperOS's Autostart setting.

## Distributing the app to other users

- GitHub Actions builds and signs a release APK for each tag and publishes it as a GitHub Release.
- Later, the app checks for new releases and offers the update itself, so the other ~20 users don't have to check by hand.

## Milestones

Each milestone ends with an APK you can install.

1. **Skeleton:** _done on 2026-12-22, apart from CI and release signing._
   - KMP project, Koin, Room and the CI build that produces a signed APK.
   - Sign-in screen: server URL, then username/password or Quick Connect.
   - The sign-in session is stored securely, plus the server reachability check.

   Status:
   - [x] Project builds locally (`make`): unit tests pass, debug APK and (unsigned, R8-shrunk) release APK build.
   - [x] Sign-in (address → username/password or Quick Connect), Keystore-encrypted session, reachability check, sign-out that deletes the account's data.
   - [x] Debug APK tested against the real server on the Poco X8 Pro.
   - [ ] First CI run on GitHub (`ci.yml`, `release.yml`) — nothing pushed yet.
   - [ ] Create the release keystore and add the `LIRA_*` repository secrets (see README).
2. **Library:** _done on 2026-12-22._
   - Full and incremental sync.
   - Browse home, artists, albums, playlists and Favourites in paged lists.
   - Local search and cover art.

   Status:
   - [x] Database v2 (auto-migrated from v1): artists, albums, album credits, songs, playlists and their items, sync state, full-text indexes. Every row belongs to one account and is deleted with it.
   - [x] Sync: first full load with a progress bar, then only changes since the last sync (measured on the server's clock). Favourites and playlist contents are refreshed on every sync. A weekly check removes deleted items and fetches any that were missed. Runs on app start, pull to refresh, "Sync now" and every 6 hours in the background (WorkManager).
   - [x] Screens: Home (recently added, playlists, favourite albums), Library tabs (Playlists, Albums, Artists, Songs, Favourites), Search (offline, accent-insensitive prefix search), album, artist and playlist pages, Account page.
   - [x] Cover art through Coil, cached on disk.
   - [x] Test on the Poco X8 Pro against the real server (first sync time, scrolling a big list, airplane mode).
   - Later: server search as a fallback when online; Jellyfin marks the album-artists endpoint as deprecated, so check it still works when the server is updated.
3. **Playback:** _code done on 2026-12-22, not yet tested on the phone._
   - The player service, mini player and full player.
   - Notification and lock-screen controls; headset and Bluetooth buttons.
   - Handling interruptions (calls, unplugging headphones).
   - Streaming cache and play reporting to Jellyfin.

   Status:
   - [x] `PlaybackService` (Media3 `MediaSessionService` + ExoPlayer): notification, lock-screen, headset and Bluetooth controls through the media session; audio focus pauses for calls, unplugging headphones pauses. Stops when the app is swiped away while paused.
   - [x] Streams the original file (`/Audio/{id}/stream?static=true`), with the access token in a header, through a 500 MB least-recently-used cache. The cache is cleared on sign-out.
   - [x] Play reporting (start, progress every 10 s, pause/resume, stop). Reports that can't be sent are handled by the offline play history (milestone 6).
   - [x] Mini player above the bottom bar, full player with seek bar. Tapping a song plays its album or playlist from there; in Songs and Favourites, that song and the next 499; in Search, only that song.
   - [ ] Test on the Poco X8 Pro: notification and lock screen, Bluetooth buttons, a phone call, unplugging headphones, screen off for a long album, airplane mode mid-song.
   - Later: files ExoPlayer can't decode (e.g. WMA) fail with a message; the server-converted quality setting in milestone 5 will cover them.
4. **Queue:** _code done on 2026-12-22, not yet tested on the phone._
   - The queue model with unit tests, shuffle and repeat.
   - Queue screen with drag to reorder and swipe to remove.
   - Saving the queue across restarts.

   Status:
   - [x] `PlayQueue` (pure Kotlin, unit-tested): "Next in queue" plays before "Next from", starting something new keeps the added songs, Fisher-Yates shuffle that keeps the current song, unshuffle back to source order, repeat off/all/one. Going back from an added song puts it back at the front of "Next in queue".
   - [x] `QueueManager` owns the queue; `PlaybackService` rebuilds ExoPlayer's flat list from it (keeping the current song playing) and the queue follows the player's own song changes. ExoPlayer's shuffle is never used.
   - [x] Database v3 (auto-migrated from v2): the queue (song ids as JSON) and the position are saved per account, restored on start, and deleted on sign-out. Songs deleted from the server are dropped on restore. A headset or Bluetooth play button with the app closed resumes the saved queue.
   - [x] Queue screen (from the full player): drag to reorder within each part, swipe to remove, tap to play. "Add to queue" in every song's menu. Shuffle and repeat buttons on the full player; a Play button on album and playlist pages (random first song with shuffle on).
   - [ ] Test on the Poco X8 Pro: reorder and remove while playing, shuffle on/off mid-album, repeat one/all, kill the app and reopen (queue and position come back), Bluetooth play after the app was swiped away.
5. **Downloads:** _code done on 2026-12-22, not yet tested on the phone._
   - The download engine and per-song state.
   - Downloading albums, playlists and Favourites; keeping playlists in sync.
   - Progress shown in the UI, a storage screen, the quality setting and the start-up file check.

   Status:
   - [x] Database v4 (auto-migrated from v3): downloaded collections, per-song download state (`Queued → Downloading → Done | Failed(reason)`), and app-wide settings. The songs to download are worked out from the library (album songs, current playlist items, favourite songs), so every sync updates downloaded playlists and Favourites; a song is deleted only when no downloaded collection includes it.
   - [x] `DownloadEngine` (unit-tested): 3 songs at a time, `.part` files resumed with HTTP Range (starting over when the server can't resume), renamed only once the size matches, then cover art. Failed songs are retried with growing waits (WorkManager backoff) until 8 failed attempts in a row; an attempt that gets anywhere resets the count. A song gone from the server is not retried.
   - [x] Runs in a WorkManager foreground worker (`dataSync`) with a progress notification, on any network or Wi-Fi only.
   - [x] On every start: done songs whose file is missing or the wrong size are queued again, and files and covers that belong to nothing are deleted. Signing out deletes the account's files.
   - [x] Playback uses the downloaded file when there is one, checked as each song opens; downloaded covers are used everywhere, offline too.
   - [x] Download buttons with progress on album and playlist pages and in the Favourites tab; a download mark on every song row. Downloads screen (from Account): space used and free, waiting and failed songs with Retry, songs downloading now, downloaded collections, quality (original, Opus or AAC at 128/192/320 kbps; applies to songs downloaded from then on), Wi-Fi only, Remove all.
   - [x] After the first download, the app asks to turn off battery optimisation and links to HyperOS's Autostart setting (also on the Downloads screen while restricted).
   - [ ] Test on the Poco X8 Pro: download an album and a big playlist, airplane mode mid-download then back, kill the app mid-download, each converted quality plays and seeks (Opus in Ogg, AAC as ADTS), add/remove songs in a downloaded playlist on the server and sync, remove a collection that shares songs with another.
   - Later: the notification permission is declared but never asked for, so on Android 13+ the download notification shows only if allowed in settings; re-downloading existing songs after a quality change.
6. **Offline mode:** _code done on 2026-12-22, not yet tested on the phone._
   - The "Downloaded" filter and greying out unplayable songs.
   - Offline play history.
   - Test runs: airplane mode, killing the app during downloads, server down, server URL changed.

   Status:
   - [x] `Connectivity`: offline means no network (Android's default network has no internet) or a server that failed its last check. The server is checked when the network comes back, when a sync fails, and when a song fails to load, then again every 15 s to 2 min while it can't be reached. Until a check fails the server counts as reachable.
   - [x] While offline, songs that aren't downloaded are greyed out and can't be tapped or added to the queue, and an "Offline" strip shows above the mini player. Playing an album, playlist or list offline queues only its downloaded songs. When a song fails to load and the app turns out to be offline, playback skips to the next downloaded song in the queue.
   - [x] "Downloaded" filter in the Library: every tab shows only what has a downloaded song (albums, artists and playlists with at least one).
   - [x] Database v5 (auto-migrated from v4): pending plays, per account. A song played past 90% (Jellyfin's rule) whose stop report can't be sent is saved, and sent later with its real date (`/UserPlayedItems/{id}?datePlayed=`, which adds to the play count), oldest first, when the server becomes reachable and after each sync. While offline, start and progress reports are dropped. A song that plays to its end reports its full length, and repeat-one counts each play.
   - [x] Account page: change the server address without signing out, for a server that moved. The new address must answer with the same server id; the library and downloads stay.
   - [ ] Test on the Poco X8 Pro: airplane mode (greyed songs, Downloaded filter, album playing only its downloaded songs, mid-song switch to airplane mode skipping to the next downloaded song), plays offline then back online (play count and last played on the server), kill the app during downloads, server down with network up, server address changed.
7. **Polish:**
   - Liking and unliking songs, editing playlists.
   - Gapless playback and ReplayGain.
   - Offering app updates from inside the app.
   - Android Auto (optional).

## Code-quality follow-ups

Left over from the clean-up after milestone 6. Each step is its own commit, ends with `make all` and `make repetitions` passing, and changes nothing the user sees unless it says so. Steps 1 and 3 go in that order; the rest can be done in any order.

1. **One account flow.** _Done; phone check pending._ `SessionManager` gets `val account: StateFlow<Account?>`, the signed-in account with repeats removed. It replaces the `sessionManager.state` → account mapping in `Downloads`, `QueueManager` (and its hand-made `this@QueueManager.account` check), `PlayHistoryUploader`, `AppViewModel` and `Connectivity`.
   - Behaviour change: changing the server address re-emits `SignedIn` today, which re-runs the download start-up check and restarts the queue's save collector. With this flow it does neither. That is the intent: the files and queue don't depend on the address, and the sync that follows the change still reconciles downloads.
   - Phone check: change the server address while a download runs (it keeps going, the queue keeps saving); sign out and in again.
2. **Server move in `SessionManager`.** _Done._ `AccountViewModel.moveTo` (look up the address, compare the server id, save, re-check, sync) moves to `suspend fun SessionManager.moveServer(input: String): ServerMove`, with `ServerMove` = `Moved | InvalidAddress | NotFound | DifferentServer`. `changeServerUrl` becomes private. The view model only maps the result to its messages and no longer needs `JellyfinConnector`.
3. **`PlayReporter` behind an interface.** _Done._ `interface PlayReportServer { suspend fun send(report: PlayReport) }` (throws when not sent, like `PlayHistoryServer`). One `JellyfinPlayServer` in `data/jellyfin` implements both server interfaces, so the SDK calls, the ticks conversion and the 15 s timeout live in one place, and `playback/` no longer imports the SDK.
   - `PlayReporter` takes the server, `PlayHistory`, `account: StateFlow<Account?>` (step 1), `online: StateFlow<Boolean>` and a `CoroutineScope`, so it can be tested without `SessionManager` or `Connectivity`.
   - New `PlayReporterTest`: online and sent; offline, a finished song is saved for later and progress is dropped; a failed send saves a finished song; the account changed before delivery, so the report is saved for the old account, not sent.
4. **Rows without injection.** _Done; phone check pending._ `TrackRow` takes `playable: Boolean` and `downloadState: DownloadState?` instead of looking up `Playability` and `Downloads` itself. A `TrackStatus` (offline-playable ids and download states, with `playable(id)` and `state(id)`) comes from one shared `StateFlow` that the Search, Library, Album and Playlist view models pass through; each screen collects it once. `OfflineBar` and `BackgroundAccessPrompt` get a `MainViewModel` for `MainScreen`. `Cover` keeps injecting `Artwork`, which only builds URLs. Lowest value of the list: it makes the components previewable but fixes nothing.
   - Phone check: offline greying and download marks in every list.
5. **Unread download columns.** _Done; phone check pending (tap "N failed" to show each song and its reason)._ Of the write-only columns, keep `DownloadEntity.quality` (re-downloading after a quality change needs it) and `TrackEntity.dateCreated` (dropping it needs a migration for no gain). Give `DownloadEntity.failure` its reader instead: the Downloads screen's "N failed" row opens the failed songs with their reasons, which milestone 5 meant to show. User-visible.
6. **Repetition check in CI.** _Done; first CI run pending._ Add `python3 scripts/find-repetitions.py` as a step in `.github/workflows/ci.yml`; it passes today.
