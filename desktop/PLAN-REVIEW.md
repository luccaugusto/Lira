# Implementation Plan Review — `desktop/PLAN.md`

Reviewed 2026-12-24 against `../PLAN.md` and `../shared/src/` (Kotlin, non-UI ≈ 3.86k lines; test counts 28/9/9/5/6/4/4/4/4 match the plan).

## Verdict

Needs revisions. No Critical findings; seven Important ones, all fixable in the plan text.

## Findings

- [Important] mpv headers: `http-header-fields` is a comma-separated string list, and the `Authorization: MediaBrowser Client="Lira", Device=…, Token=…` header has commas, so mpv splits it into broken headers. Suggested fix: for streams, send only `X-Emby-Token: <token>` (no commas). State this in Contracts (`Location::Stream.headers`) and Task 13.
- [Important] mpv `loadfile` syntax: `loadfile <url> <flags> <index> <options>` with an `index` argument exists only from mpv 0.38. Ubuntu 24.04 (CI, release build) ships 0.37, and the user's mpv version is not known (mpv is not installed on this machine now). Suggested fix: call `loadfile` through `mpv_command_node` with named arguments (`url`, `flags`, `options` map). That works on every version. Add "mpv ≥ X" to the PKGBUILD `depends` and a version check at start.
- [Important] `AudioBackend` contract: it does not say how `BackendEvent`s reach the coordinator, and nothing ties an event to a load. `AdvancedToNext` can race `set_next` (the user adds to the queue while mpv is already moving on to the old next song), and then the coordinator moves the queue to the wrong song. Suggested fix: the backend gets an `mpsc::UnboundedSender<BackendEvent>` at construction (or `fn events() -> Receiver`). `load`/`set_next` take a `u64` token, and `AdvancedToNext { token }` / `Ended { token }` / `Failed { token }` echo it back. The coordinator ignores stale tokens. Add a coordinator test: `set_next(B)` then a late `AdvancedToNext(token of A)` → the queue follows A, and B is set as next again.
- [Important] FTS rowid stability: `artists`, `albums` and `tracks` have composite TEXT primary keys, so their `rowid` is implicit. SQLite may renumber implicit rowids on `VACUUM`, and that silently breaks external-content FTS (`content_rowid='rowid'`). Suggested fix: give each table `pk INTEGER PRIMARY KEY` + `UNIQUE (account_id, id)`, upsert on that unique key, and use `content_rowid='pk'`. Or forbid `VACUUM` and run `INSERT INTO x_fts(x_fts) VALUES('rebuild')` after any vacuum. The first fix is cheaper now than as migration 2.
- [Important] No reachability contract: `Connectivity` (Task 16) needs a server check (Android's `ServerReachability`: `check()`, `mark_reachable()`, an 8 s timeout), but Contracts has no trait for it, and Task 16 then has to change the contract. Suggested fix: add `trait ServerReachability { async fn check(&self) -> bool; }` to `server.rs`, implemented in `lira-jellyfin` with `GET /System/Info/Public`.
- [Important] Locator gap: Task 12 tests use a `Locator`, Tasks 13–14 play audio, but the only real `Locator` implementation is in Task 18. Tasks 13–17 have no way to make stream URLs. Suggested fix: Task 14 adds a stream-only `Locator` in `services.rs` (it uses `urls.rs` from Task 7), and Task 18 extends it with local files.
- [Important] False parallelism and shared files:
  - Tasks 6 and 8 both write `store/library.rs`. 8 is blocked only by 3, so it can run beside 6. Split it into `store/library_write.rs` (6) and `store/library.rs` (8), or make 8 wait for 6.
  - Every core task adds `mod` lines to `lira-core/src/lib.rs` and `store/mod.rs`, and every desktop task edits `app.rs`/`message.rs`/`services.rs`. Have Task 1 create every module file from the File Map as an empty stub, already declared, so workers never edit the module roots. Name which tasks edit `services.rs`/`app.rs`: Task 15 (MPRIS must be wired in `services.rs`/`main.rs`) is parallel with 13 but lists neither file.
  - Task 6's `server.rs` refers to `PlayReport` (Task 12) and `DownloadQuality` (Task 2). Move `PlayReport` into `model.rs` (Task 2) so `server.rs` compiles at Task 6.
- [Minor] Task 12 is blocked by 10 (library screens), but the coordinator only needs 3, 8 and 11. Unblocking it lets the riskiest core logic start earlier, beside 9–10. The PR shape can stay the same.
- [Minor] `async fn` in traits is not dyn-compatible. The contract mixes `#[async_trait]` with native async in traits. Choose one now: `async_trait` everywhere (the services hold `Arc<dyn …>`), or generics everywhere. Otherwise each worker chooses on their own.
- [Minor] "Local library later" says the queue stores `(account_id, track_id)`, but `queue_state` is one row per account holding `PlayQueue<String>`. Either change the claim or make the item `(AccountId, String)`. The claim is not true as written.
- [Minor] `PlaybackCoordinator::spawn(backend, locator, store, reporter, clock)` will need `PlayHistory` (Task 16) and the playability/connectivity inputs. Say now that its arguments grow through a `CoordinatorDeps` struct, so Task 16 does not reopen a contract.
- [Minor] `downloads` has no index on `(account_id, state)` (Android has one). `next_queued` and `summary` scan the table.
- [Minor] System packages are not listed:
  - CI needs more than `libmpv-dev`: possibly `libxkbcommon-dev`, plus `libdbus-1-dev` if `keyring` uses the libdbus backend.
  - Choose `keyring` features `async-secret-service` + `tokio` + `crypto-rust` (pure-Rust zbus) and say so in the Stack table.
  - The PKGBUILD `depends` also needs `libxkbcommon`, `fontconfig`/`freetype2` and `vulkan-icd-loader` (optional; tiny-skia is the fallback).
- [Minor] Task 19 says "`PlaylistEditor` ported from the Android working tree". It is committed now (`1b10bca`), so cite the file.
- [Minor] Release versioning: the plan does not say where `<version>` in the tarball name comes from (`Cargo.toml` or the Android `versionName` that releases on every push to main).
- [Minor] ReplayGain on converted downloads: ffmpeg transcodes may drop the ReplayGain/R128 tags. Add it to Task 18's manual check ("converted Opus download keeps ReplayGain").
- [Minor] Memory target: wgpu alone often uses 100–200 MB RSS, so 150 MB is optimistic. The tiny-skia fallback is already in the plan, so this is only a note.

## Requirement Traceability

- Spotify-style queue: Tasks 11, 12, 14.
- Offline-first library: Tasks 3, 6, 8, 10.
- Reliable downloads: Tasks 17, 18.
- Offline mode: Tasks 16, 18 (needs the reachability contract).
- Play reporting + offline plays: Tasks 12, 16.
- Favourites + playlist editing: Task 19.
- Gapless: Tasks 12, 13 (needs event tokens).
- ReplayGain: Task 13; downloads unclear (see the Minor finding).
- MPRIS / media keys: Task 15.
- Local library: out of scope, seams only. The queue claim is inaccurate.
- Android untouched: File Map + Final Verification `make test`.

## Test Strategy

- Core behaviour goes through `lira-core`'s public API with fakes. Good seam, no system libraries.
- Ported suites: counts verified against the Kotlin tests.
- Coordinator: good list. Add the stale-token race and "a queue edit during `AdvancedToNext`".
- Store: add a "VACUUM then search still hits" test if the implicit-rowid design is kept.
- Jellyfin: wiremock + fixtures. Add one test that the stream headers contain no comma (or that `X-Emby-Token` is used).
- Manual: justified for mpv, MPRIS, keyring, NetworkManager and iced views.
- Artifact: inline in the plan. Gaps: the ones above only.

## Parallelization Review

- 2 ∥ 3: safe (different modules) once module stubs exist.
- 4 ∥ 6 ∥ 11: safe once `PlayReport` moves to `model.rs`.
- 6 ∥ 8: unsafe today (`store/library.rs`). Split the file or make it sequential.
- 7 ∥ 8 ∥ 9: safe (different crates/modules).
- 13 ∥ 15: unsafe for wiring (`services.rs`, `main.rs`). Give 15 a `mpris::spawn(handle)` entry and let 14 or a follow-up wire it, or make it sequential.
- 17 ∥ 19: safe if 19's local favourite write goes in a file 17 doesn't touch (say `store/library_write.rs` or `favorites.rs`).

## Model Routing Review

- Task 5 (UI architecture), Task 9 (virtual list), Task 12 (coordinator): judgment. Correct.
- Task 13 (mpv): integration, but with the token/race design and the loadfile/version issues it carries real design risk. Either settle those in the contract (recommended), or raise it to judgment.
- Tasks 2, 11, 1, 20: mechanical. Correct.
- Escalation triggers are present and specific.

## PR Boundary

- Same PR: the 8 stacked milestone PRs are sound. Each is desktop-only and can be rolled back alone.
- Change: if Task 12 is unblocked from 10, it can still ride in PR 4. No change to the PR shape is needed.
- Follow-up: queue dragging, tray icon, local library (already deferred).

## Next Step

A: revise the plan for the seven Important findings (header commas, loadfile form, event tokens, FTS rowid, reachability trait, stream locator in Task 14, file ownership/stubs). Then D (execute) with no further review needed.
