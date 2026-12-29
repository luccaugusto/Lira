use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::clock::Clock;
use crate::model::AccountId;
use crate::server::{LibraryKind, LibrarySource, RemoteItems, ServerError};
use crate::store::library_write::SyncState;
use crate::store::{Store, StoreError};

/// How often a started `SyncRunner` syncs; pass it to `SyncRunner::new` outside tests.
pub const DEFAULT_SYNC_PERIOD: Duration = Duration::from_secs(6 * 60 * 60);
const PAGE_SIZE: u32 = 500;
const ID_CHUNK: usize = 100;
/// Re-fetches a little before the last sync, so items saved while it ran are not lost.
const OVERLAP_MS: i64 = 5 * 60 * 1000;
const DELETION_CHECK_INTERVAL_MS: i64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncStatus {
    Idle,
    /// `done` of `total` items of `kind` fetched; `total` is 0 until the server has said.
    Running {
        first_sync: bool,
        kind: Option<LibraryKind>,
        done: u32,
        total: u32,
    },
    /// The last sync stopped, usually because the server could not be reached.
    Failed(String),
}

#[derive(thiserror::Error, Debug)]
enum SyncError {
    #[error(transparent)]
    Server(#[from] ServerError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

tokio::task_local! {
    static SYNCING: AccountId;
}

/// The account being synced, when called from a [`LibrarySync::sync`]; a shared source
/// checks it to refuse calls meant for another account.
pub fn syncing_account() -> Option<AccountId> {
    SYNCING.try_with(|account| *account).ok()
}

/// Sets the status back to idle if a sync is dropped part-way.
struct IdleOnDrop<'a> {
    status: &'a watch::Sender<SyncStatus>,
    armed: bool,
}

impl Drop for IdleOnDrop<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.status.send_replace(SyncStatus::Idle);
        }
    }
}

/// Copies one account's library from the server into the store.
///
/// The first sync loads everything. Later syncs fetch only what the server saved since the previous one,
/// plus every favourite flag and playlist's contents, which change without the item being saved.
/// Once a week a sync also compares every id with the server, to remove deleted items and fetch any that were missed.
pub struct LibrarySync {
    store: Store,
    source: Arc<dyn LibrarySource>,
    clock: Arc<dyn Clock>,
    status: watch::Sender<SyncStatus>,
    lock: tokio::sync::Mutex<()>,
}

impl LibrarySync {
    pub fn new(store: Store, source: Arc<dyn LibrarySource>, clock: Arc<dyn Clock>) -> Self {
        Self {
            store,
            source,
            clock,
            status: watch::channel(SyncStatus::Idle).0,
            lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn status(&self) -> watch::Receiver<SyncStatus> {
        self.status.subscribe()
    }

    /// Returns false when the sync failed; the status then says why. Calls made while a sync is running wait for it.
    pub async fn sync(&self, account: AccountId) -> bool {
        let _lock = self.lock.lock().await;
        let mut guard = IdleOnDrop {
            status: &self.status,
            armed: true,
        };
        let result = SYNCING.scope(account, self.run(account)).await;
        guard.armed = false;
        match result {
            Ok(()) => {
                self.status.send_replace(SyncStatus::Idle);
                true
            }
            Err(e) => {
                self.status.send_replace(SyncStatus::Failed(e.to_string()));
                false
            }
        }
    }

    fn set_running(&self, first_sync: bool, kind: Option<LibraryKind>, done: u32, total: u32) {
        self.status.send_replace(SyncStatus::Running {
            first_sync,
            kind,
            done,
            total,
        });
    }

    async fn run(&self, account: AccountId) -> Result<(), SyncError> {
        let started_at = self.clock.now_ms();
        let state = self.store.sync_state(account).await?;
        let changes_since = state.and_then(|s| s.changes_since);
        let first_sync = changes_since.is_none();
        let last_deletion_check = state.and_then(|s| s.last_deletion_check);
        let check_all = !first_sync
            && last_deletion_check
                .is_none_or(|last| started_at - last >= DELETION_CHECK_INTERVAL_MS);
        let full_pass = first_sync || check_all;
        self.set_running(first_sync, None, 0, 0);

        let mut server_time = None;
        for kind in LibraryKind::ALL {
            if kind == LibraryKind::Artists && !full_pass {
                continue;
            }
            let since = match kind {
                LibraryKind::Artists => None,
                _ => changes_since.map(|t| t - OVERLAP_MS),
            };
            let mut start = 0u32;
            loop {
                let page = self.source.items(kind, start, PAGE_SIZE, since).await?;
                server_time = server_time.or(page.server_time_ms);
                let fetched = page.items.len() as u32;
                self.save(account, page.items).await?;
                start += fetched;
                self.set_running(first_sync, Some(kind), start, page.total);
                if fetched == 0 || start >= page.total {
                    break;
                }
            }
        }

        if check_all {
            self.reconcile(account).await?;
        }

        for chunk in self
            .store
            .missing_artist_ids(account)
            .await?
            .chunks(ID_CHUNK)
        {
            let items = self
                .source
                .items_by_ids(LibraryKind::Artists, chunk)
                .await?;
            self.save(account, items).await?;
        }

        self.set_running(first_sync, None, 0, 0);
        for playlist_id in self
            .store
            .library_ids(account, LibraryKind::Playlists)
            .await?
        {
            let track_ids = self.source.playlist_track_ids(&playlist_id).await?;
            self.store
                .replace_playlist_items(account, playlist_id, track_ids)
                .await?;
        }

        for kind in [
            LibraryKind::Artists,
            LibraryKind::Albums,
            LibraryKind::Tracks,
        ] {
            let ids = self.source.favorite_ids(kind).await?;
            self.store
                .set_favorites(account, kind, ids.into_iter().collect())
                .await?;
        }

        self.store
            .save_sync_state(
                account,
                SyncState {
                    // The server's own clock, so a wrong local clock cannot make later syncs skip changes.
                    changes_since: Some(server_time.unwrap_or(started_at)),
                    last_deletion_check: if full_pass {
                        Some(started_at)
                    } else {
                        last_deletion_check
                    },
                },
            )
            .await?;
        Ok(())
    }

    /// Deletes what the server no longer has and fetches what an earlier sync missed.
    async fn reconcile(&self, account: AccountId) -> Result<(), SyncError> {
        for kind in LibraryKind::ALL {
            let remote = self.source.ids(kind).await?;
            let local: HashSet<String> = self
                .store
                .library_ids(account, kind)
                .await?
                .into_iter()
                .collect();
            // The id list can miss items that moved while it was paged, so each is asked for again.
            let gone: Vec<String> = local.difference(&remote).cloned().collect();
            for chunk in gone.chunks(ID_CHUNK) {
                let found = self.source.items_by_ids(kind, chunk).await?;
                let still_there = item_ids(&found);
                let deleted: Vec<String> = chunk
                    .iter()
                    .filter(|id| !still_there.contains(*id))
                    .cloned()
                    .collect();
                self.save(account, found).await?;
                if !deleted.is_empty() {
                    self.store
                        .delete_library_items(account, kind, deleted)
                        .await?;
                }
            }
            let unknown: Vec<String> = remote.difference(&local).cloned().collect();
            for chunk in unknown.chunks(ID_CHUNK) {
                let items = self.source.items_by_ids(kind, chunk).await?;
                self.save(account, items).await?;
            }
        }
        Ok(())
    }

    async fn save(&self, account: AccountId, items: RemoteItems) -> Result<(), StoreError> {
        if items.is_empty() {
            return Ok(());
        }
        match items {
            RemoteItems::Artists(v) => self.store.upsert_artists(account, v).await,
            RemoteItems::Albums(v) => self.store.upsert_albums(account, v).await,
            RemoteItems::Tracks(v) => self.store.upsert_tracks(account, v).await,
            RemoteItems::Playlists(v) => self.store.upsert_playlists(account, v).await,
        }
    }
}

fn item_ids(items: &RemoteItems) -> HashSet<String> {
    match items {
        RemoteItems::Artists(v) => v.iter().map(|x| x.id.clone()).collect(),
        RemoteItems::Albums(v) => v.iter().map(|x| x.0.id.clone()).collect(),
        RemoteItems::Tracks(v) => v.iter().map(|x| x.id.clone()).collect(),
        RemoteItems::Playlists(v) => v.iter().map(|x| x.id.clone()).collect(),
    }
}

type Listener = Arc<dyn Fn(AccountId) -> BoxFuture<'static, ()> + Send + Sync>;

/// Runs library syncs in the background: at start, periodically, and on demand.
pub struct SyncRunner {
    sync: Arc<LibrarySync>,
    period: Duration,
    listeners: Arc<Mutex<Vec<Listener>>>,
    task: Mutex<Option<JoinHandle<()>>>,
    requested: Mutex<Option<JoinHandle<()>>>,
}

impl SyncRunner {
    pub fn new(sync: Arc<LibrarySync>, period: Duration) -> Self {
        Self {
            sync,
            period,
            listeners: Arc::default(),
            task: Mutex::new(None),
            requested: Mutex::new(None),
        }
    }

    pub fn status(&self) -> watch::Receiver<SyncStatus> {
        self.sync.status()
    }

    /// `listener` runs after each sync that succeeds, before the sync counts as finished.
    pub fn on_synced<F, Fut>(&self, listener: F)
    where
        F: Fn(AccountId) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Arc::new(move |account| Box::pin(listener(account))));
    }

    /// Syncs `account` now, then every period, replacing any earlier schedule and stopping
    /// any requested sync.
    pub fn start(&self, account: AccountId) {
        self.stop();
        let sync = self.sync.clone();
        let listeners = self.listeners.clone();
        let period = self.period;
        let handle = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(period);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                run(&sync, &listeners, account).await;
            }
        });
        self.stop_with(Some(handle));
    }

    /// Stops the schedule and any requested sync, and sets the status to idle.
    pub fn stop(&self) {
        self.stop_with(None);
        if let Some(job) = self
            .requested
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            job.abort();
        }
        self.sync.status.send_replace(SyncStatus::Idle);
    }

    /// Starts a sync in the background unless one started here is still running.
    pub fn request(&self, account: AccountId) {
        let mut job = self.requested.lock().unwrap_or_else(|e| e.into_inner());
        if job.as_ref().is_some_and(|j| !j.is_finished()) {
            return;
        }
        let sync = self.sync.clone();
        let listeners = self.listeners.clone();
        *job = Some(tokio::spawn(async move {
            run(&sync, &listeners, account).await;
        }));
    }

    fn stop_with(&self, next: Option<JoinHandle<()>>) {
        let mut task = self.task.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = std::mem::replace(&mut *task, next) {
            old.abort();
        }
    }

    /// Runs a sync and waits for it.
    pub async fn sync_now(&self, account: AccountId) -> bool {
        run(&self.sync, &self.listeners, account).await
    }
}

impl Drop for SyncRunner {
    fn drop(&mut self) {
        self.stop();
    }
}

async fn run(sync: &LibrarySync, listeners: &Mutex<Vec<Listener>>, account: AccountId) -> bool {
    let synced = sync.sync(account).await;
    if synced {
        let listeners: Vec<Listener> = listeners.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for listener in listeners {
            listener(account).await;
        }
    }
    synced
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::FakeClock;
    use crate::model::{AccountKind, Album, AlbumCredit, Artist, Playlist, Session, Track};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const MINUTE: i64 = 60_000;
    const DAY: i64 = 24 * 60 * MINUTE;

    fn artist(id: &str) -> Artist {
        Artist {
            id: id.into(),
            name: id.into(),
            sort_name: id.into(),
            image_tag: None,
            is_favorite: false,
        }
    }

    fn album(id: &str, artist_id: &str) -> (Album, Vec<AlbumCredit>) {
        (
            Album {
                id: id.into(),
                name: id.into(),
                sort_name: id.into(),
                artist_name: artist_id.into(),
                year: None,
                image_tag: None,
                is_favorite: false,
                date_created: None,
            },
            vec![AlbumCredit {
                album_id: id.into(),
                artist_id: artist_id.into(),
                position: 0,
            }],
        )
    }

    fn track(id: &str) -> Track {
        Track {
            id: id.into(),
            name: id.into(),
            album_id: None,
            album_name: None,
            artist_names: "Artist".into(),
            disc_number: None,
            track_number: None,
            duration_ms: None,
            image_item_id: None,
            image_tag: None,
            is_favorite: false,
            date_created: None,
        }
    }

    fn playlist(id: &str) -> Playlist {
        Playlist {
            id: id.into(),
            name: id.into(),
            sort_name: id.into(),
            image_tag: None,
        }
    }

    #[derive(Default)]
    struct SourceState {
        artists: Vec<Artist>,
        albums: Vec<(Album, Vec<AlbumCredit>)>,
        tracks: Vec<Track>,
        playlists: Vec<Playlist>,
        playlist_tracks: HashMap<String, Vec<String>>,
        favorites: HashSet<String>,
        changed_since_seen: Vec<(LibraryKind, Option<i64>)>,
        server_time: Option<i64>,
        album_artists_listed: bool,
        hide_changes: bool,
        failing: bool,
        /// Left out of `ids` though the server still has them.
        unlisted: HashSet<String>,
        syncing_accounts: Vec<Option<AccountId>>,
    }

    struct FakeSource(Mutex<SourceState>);

    impl FakeSource {
        fn new() -> Arc<Self> {
            Arc::new(Self(Mutex::new(SourceState {
                album_artists_listed: true,
                ..Default::default()
            })))
        }

        fn with<R>(&self, f: impl FnOnce(&mut SourceState) -> R) -> R {
            f(&mut self.0.lock().unwrap())
        }
    }

    fn select(s: &SourceState, kind: LibraryKind) -> RemoteItems {
        match kind {
            LibraryKind::Artists if s.album_artists_listed => {
                RemoteItems::Artists(s.artists.clone())
            }
            LibraryKind::Artists => RemoteItems::Artists(vec![]),
            LibraryKind::Albums => RemoteItems::Albums(s.albums.clone()),
            LibraryKind::Tracks => RemoteItems::Tracks(s.tracks.clone()),
            LibraryKind::Playlists => RemoteItems::Playlists(s.playlists.clone()),
        }
    }

    fn ids_of(items: &RemoteItems) -> Vec<String> {
        match items {
            RemoteItems::Artists(v) => v.iter().map(|x| x.id.clone()).collect(),
            RemoteItems::Albums(v) => v.iter().map(|x| x.0.id.clone()).collect(),
            RemoteItems::Tracks(v) => v.iter().map(|x| x.id.clone()).collect(),
            RemoteItems::Playlists(v) => v.iter().map(|x| x.id.clone()).collect(),
        }
    }

    fn slice(items: RemoteItems, start: usize, limit: usize) -> RemoteItems {
        fn cut<T>(v: Vec<T>, start: usize, limit: usize) -> Vec<T> {
            v.into_iter().skip(start).take(limit).collect()
        }
        match items {
            RemoteItems::Artists(v) => RemoteItems::Artists(cut(v, start, limit)),
            RemoteItems::Albums(v) => RemoteItems::Albums(cut(v, start, limit)),
            RemoteItems::Tracks(v) => RemoteItems::Tracks(cut(v, start, limit)),
            RemoteItems::Playlists(v) => RemoteItems::Playlists(cut(v, start, limit)),
        }
    }

    fn only(items: RemoteItems, ids: &[String]) -> RemoteItems {
        fn keep<T>(v: Vec<T>, ids: &[String], id: impl Fn(&T) -> &String) -> Vec<T> {
            v.into_iter().filter(|x| ids.contains(id(x))).collect()
        }
        match items {
            RemoteItems::Artists(v) => RemoteItems::Artists(keep(v, ids, |x| &x.id)),
            RemoteItems::Albums(v) => RemoteItems::Albums(keep(v, ids, |x| &x.0.id)),
            RemoteItems::Tracks(v) => RemoteItems::Tracks(keep(v, ids, |x| &x.id)),
            RemoteItems::Playlists(v) => RemoteItems::Playlists(keep(v, ids, |x| &x.id)),
        }
    }

    #[async_trait::async_trait]
    impl LibrarySource for FakeSource {
        async fn items(
            &self,
            kind: LibraryKind,
            start: u32,
            limit: u32,
            changed_since_ms: Option<i64>,
        ) -> Result<crate::server::RemotePage, ServerError> {
            self.with(|s| {
                if s.failing {
                    return Err(ServerError::Unreachable);
                }
                if start == 0 {
                    s.changed_since_seen.push((kind, changed_since_ms));
                }
                let all = if s.hide_changes && changed_since_ms.is_some() {
                    slice(select(s, kind), 0, 0)
                } else {
                    select(s, kind)
                };
                let total = ids_of(&select(s, kind)).len() as u32;
                let total = if s.hide_changes && changed_since_ms.is_some() {
                    0
                } else {
                    total
                };
                Ok(crate::server::RemotePage {
                    items: slice(all, start as usize, limit as usize),
                    total,
                    server_time_ms: s.server_time,
                })
            })
        }

        async fn items_by_ids(
            &self,
            kind: LibraryKind,
            ids: &[String],
        ) -> Result<RemoteItems, ServerError> {
            Ok(self.with(|s| {
                let listed = std::mem::replace(&mut s.album_artists_listed, true);
                let all = select(s, kind);
                s.album_artists_listed = listed;
                only(all, ids)
            }))
        }

        async fn ids(&self, kind: LibraryKind) -> Result<HashSet<String>, ServerError> {
            Ok(self.with(|s| {
                s.syncing_accounts.push(syncing_account());
                ids_of(&select(s, kind))
                    .into_iter()
                    .filter(|id| !s.unlisted.contains(id))
                    .collect()
            }))
        }

        async fn favorite_ids(&self, kind: LibraryKind) -> Result<HashSet<String>, ServerError> {
            Ok(self.with(|s| {
                ids_of(&select(s, kind))
                    .into_iter()
                    .filter(|id| s.favorites.contains(id))
                    .collect()
            }))
        }

        async fn playlist_track_ids(&self, playlist_id: &str) -> Result<Vec<String>, ServerError> {
            Ok(self.with(|s| {
                s.playlist_tracks
                    .get(playlist_id)
                    .cloned()
                    .unwrap_or_default()
            }))
        }
    }

    struct Fixture {
        store: Store,
        account: AccountId,
        source: Arc<FakeSource>,
        clock: Arc<FakeClock>,
        sync: Arc<LibrarySync>,
    }

    async fn fixture() -> Fixture {
        let store = Store::open_in_memory().unwrap();
        let account = store
            .upsert_account(
                AccountKind::Jellyfin,
                &Session {
                    server_id: "server".into(),
                    server_url: "http://h".into(),
                    server_name: "Home".into(),
                    user_id: "user".into(),
                    user_name: "Ann".into(),
                },
            )
            .await
            .unwrap();
        let source = FakeSource::new();
        let clock = Arc::new(FakeClock::new(1_000_000_000));
        let sync = Arc::new(LibrarySync::new(
            store.clone(),
            source.clone(),
            clock.clone(),
        ));
        Fixture {
            store,
            account,
            source,
            clock,
            sync,
        }
    }

    impl Fixture {
        async fn strings(&self, sql: &'static str) -> Vec<String> {
            let account = self.account;
            self.store
                .call(move |c| {
                    c.prepare(sql)?
                        .query_map([account], |r| r.get::<_, String>(0))?
                        .collect()
                })
                .await
                .unwrap()
        }

        async fn ids(&self, kind: LibraryKind) -> Vec<String> {
            let mut ids = self.store.library_ids(self.account, kind).await.unwrap();
            ids.sort();
            ids
        }
    }

    #[tokio::test]
    async fn first_sync_loads_the_whole_library() {
        let f = fixture().await;
        f.source.with(|s| {
            s.artists.push(artist("ar"));
            s.albums.push(album("al", "ar"));
            s.tracks.extend([track("t1"), track("t2")]);
            s.playlists.push(playlist("p"));
            s.playlist_tracks
                .insert("p".into(), vec!["t2".into(), "t1".into(), "t2".into()]);
            s.favorites.insert("t2".into());
            s.server_time = Some(42);
        });

        assert!(f.sync.sync(f.account).await);

        assert_eq!(f.ids(LibraryKind::Artists).await, ["ar"]);
        assert_eq!(f.ids(LibraryKind::Albums).await, ["al"]);
        assert_eq!(f.ids(LibraryKind::Tracks).await, ["t1", "t2"]);
        assert_eq!(
            f.strings("SELECT album_id || '/' || artist_id || '/' || position FROM album_artists WHERE account_id = ?1")
                .await,
            ["al/ar/0"]
        );
        assert_eq!(
            f.strings(
                "SELECT track_id FROM playlist_items WHERE account_id = ?1 ORDER BY position"
            )
            .await,
            ["t2", "t1", "t2"]
        );
        assert_eq!(
            f.strings("SELECT id FROM tracks WHERE account_id = ?1 AND is_favorite = 1")
                .await,
            ["t2"]
        );
        assert_eq!(
            f.store.sync_state(f.account).await.unwrap(),
            Some(SyncState {
                changes_since: Some(42),
                last_deletion_check: Some(f.clock.now_ms()),
            })
        );
        let seen = f.source.with(|s| s.changed_since_seen.clone());
        let tracks: Vec<_> = seen
            .iter()
            .filter(|(k, _)| *k == LibraryKind::Tracks)
            .collect();
        assert_eq!(tracks, [&(LibraryKind::Tracks, None)]);
    }

    #[tokio::test]
    async fn later_syncs_ask_only_for_changes_and_skip_artists() {
        let f = fixture().await;
        f.source.with(|s| {
            s.artists.push(artist("ar"));
            s.albums.push(album("al", "ar"));
            s.tracks.push(track("t1"));
            s.server_time = Some(50 * MINUTE);
        });
        f.sync.sync(f.account).await;
        f.source.with(|s| s.changed_since_seen.clear());
        f.clock.advance(DAY);

        f.sync.sync(f.account).await;

        let seen = f.source.with(|s| s.changed_since_seen.clone());
        let kinds: Vec<_> = seen.iter().map(|(k, _)| *k).collect();
        assert_eq!(
            kinds,
            [
                LibraryKind::Albums,
                LibraryKind::Tracks,
                LibraryKind::Playlists
            ]
        );
        assert!(seen.iter().all(|(_, since)| *since == Some(45 * MINUTE)));
    }

    #[tokio::test]
    async fn album_artists_missing_locally_are_fetched() {
        let f = fixture().await;
        f.source.with(|s| {
            s.artists.push(artist("ar"));
            s.albums.push(album("al", "ar"));
            s.album_artists_listed = false;
        });

        f.sync.sync(f.account).await;

        assert_eq!(f.ids(LibraryKind::Artists).await, ["ar"]);
    }

    #[tokio::test]
    async fn weekly_check_removes_deleted_items_and_fetches_missed_ones() {
        let f = fixture().await;
        f.source.with(|s| {
            s.artists.push(artist("ar"));
            s.albums.push(album("al", "ar"));
            s.tracks.extend([track("t1"), track("t2")]);
        });
        f.sync.sync(f.account).await;
        f.source.with(|s| {
            s.tracks.retain(|t| t.id != "t2");
            s.tracks.push(track("t3"));
            // An incremental sync would miss t3, as the server reports no changes.
            s.hide_changes = true;
        });
        f.clock.advance(8 * DAY);

        f.sync.sync(f.account).await;

        assert_eq!(f.ids(LibraryKind::Tracks).await, ["t1", "t3"]);
        assert_eq!(
            f.store
                .sync_state(f.account)
                .await
                .unwrap()
                .unwrap()
                .last_deletion_check,
            Some(f.clock.now_ms())
        );
    }

    #[tokio::test]
    async fn weekly_check_keeps_items_the_id_list_missed() {
        let f = fixture().await;
        f.source
            .with(|s| s.tracks.extend([track("t1"), track("t2")]));
        f.sync.sync(f.account).await;
        f.source.with(|s| {
            s.unlisted.insert("t2".into());
            s.hide_changes = true;
        });
        f.clock.advance(8 * DAY);

        assert!(f.sync.sync(f.account).await);

        assert_eq!(f.ids(LibraryKind::Tracks).await, ["t1", "t2"]);
        let seen = f.source.with(|s| s.syncing_accounts.clone());
        assert!(!seen.is_empty());
        assert!(seen.iter().all(|account| *account == Some(f.account)));
    }

    #[tokio::test]
    async fn only_changed_favourite_flags_are_written() {
        let f = fixture().await;
        f.source.with(|s| {
            s.tracks.extend([track("t1"), track("t2"), track("t3")]);
            s.favorites.insert("t1".into());
        });
        f.sync.sync(f.account).await;
        f.store
            .call(|c| {
                c.execute_batch(
                    "CREATE TEMP TABLE updated (id TEXT);
                     CREATE TEMP TRIGGER count_updates AFTER UPDATE ON main.tracks
                     BEGIN INSERT INTO updated VALUES (NEW.id); END;",
                )
            })
            .await
            .unwrap();
        f.source.with(|s| {
            s.hide_changes = true;
            s.favorites.insert("t2".into());
        });

        f.sync.sync(f.account).await;

        let updated: Vec<String> = f
            .store
            .call(|c| {
                c.prepare("SELECT id FROM updated")?
                    .query_map([], |r| r.get(0))?
                    .collect()
            })
            .await
            .unwrap();
        assert_eq!(updated, ["t2"]);
    }

    #[tokio::test]
    async fn stopping_the_runner_clears_a_failure() {
        let f = fixture().await;
        f.source.with(|s| s.failing = true);
        let runner = SyncRunner::new(f.sync.clone(), DEFAULT_SYNC_PERIOD);
        runner.sync_now(f.account).await;
        assert!(matches!(*runner.status().borrow(), SyncStatus::Failed(_)));

        runner.stop();

        assert_eq!(*runner.status().borrow(), SyncStatus::Idle);
    }

    #[tokio::test]
    async fn starting_the_runner_stops_a_requested_sync() {
        let f = fixture().await;
        let runner = SyncRunner::new(f.sync.clone(), DEFAULT_SYNC_PERIOD);
        let lock = f.sync.lock.lock().await;
        runner.request(f.account);

        runner.start(f.account);

        assert!(runner.requested.lock().unwrap().is_none());
        drop(lock);
        runner.stop();
    }

    #[test]
    fn no_account_is_syncing_outside_a_sync() {
        assert_eq!(syncing_account(), None);
    }

    #[tokio::test]
    async fn unreachable_server_fails_without_saving_progress() {
        let f = fixture().await;
        f.source.with(|s| {
            s.tracks.push(track("t1"));
            s.failing = true;
        });

        assert!(!f.sync.sync(f.account).await);

        assert!(matches!(*f.sync.status().borrow(), SyncStatus::Failed(_)));
        assert_eq!(f.store.sync_state(f.account).await.unwrap(), None);
    }

    #[tokio::test]
    async fn library_writes_bump_the_library_topic() {
        let f = fixture().await;
        let rx = f.store.changes(crate::store::Topic::Library);
        f.source.with(|s| s.tracks.push(track("t1")));
        f.sync.sync(f.account).await;
        assert!(rx.has_changed().unwrap());
    }

    #[tokio::test]
    async fn runner_syncs_at_start_and_every_period_and_notifies_listeners() {
        let f = fixture().await;
        f.source.with(|s| s.tracks.push(track("t1")));
        let runner = SyncRunner::new(f.sync.clone(), Duration::from_millis(40));
        let synced = Arc::new(AtomicUsize::new(0));
        let counter = synced.clone();
        runner.on_synced(move |_| {
            let counter = counter.clone();
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
            }
        });

        runner.start(f.account);
        tokio::time::timeout(Duration::from_secs(5), async {
            while synced.load(Ordering::SeqCst) < 3 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("periodic syncs");
        runner.stop();
        assert_eq!(f.ids(LibraryKind::Tracks).await, ["t1"]);

        let before = synced.load(Ordering::SeqCst);
        assert!(runner.sync_now(f.account).await);
        assert_eq!(synced.load(Ordering::SeqCst), before + 1);
    }

    #[tokio::test]
    async fn request_does_nothing_while_a_requested_sync_runs() {
        let f = fixture().await;
        f.source.with(|s| s.tracks.push(track("t1")));
        let runner = SyncRunner::new(f.sync.clone(), DEFAULT_SYNC_PERIOD);
        let synced = Arc::new(AtomicUsize::new(0));
        let counter = synced.clone();
        runner.on_synced(move |_| {
            let counter = counter.clone();
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
            }
        });

        runner.request(f.account);
        runner.request(f.account);
        tokio::time::timeout(Duration::from_secs(5), async {
            while synced.load(Ordering::SeqCst) < 1 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("requested sync");
        tokio::time::sleep(Duration::from_millis(100)).await;

        assert_eq!(synced.load(Ordering::SeqCst), 1);
        let runs = f.source.with(|s| {
            s.changed_since_seen
                .iter()
                .filter(|(k, _)| *k == LibraryKind::Tracks)
                .count()
        });
        assert_eq!(runs, 1);
    }

    #[tokio::test]
    async fn runner_skips_listeners_when_the_sync_fails() {
        let f = fixture().await;
        f.source.with(|s| s.failing = true);
        let runner = SyncRunner::new(f.sync.clone(), Duration::from_secs(3600));
        let synced = Arc::new(AtomicUsize::new(0));
        let counter = synced.clone();
        runner.on_synced(move |_| {
            let counter = counter.clone();
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
            }
        });

        assert!(!runner.sync_now(f.account).await);
        assert_eq!(synced.load(Ordering::SeqCst), 0);
    }
}
