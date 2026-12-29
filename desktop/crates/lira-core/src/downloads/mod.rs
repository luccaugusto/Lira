pub mod engine;
pub mod quality;
pub mod storage;
pub mod transport;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::clock::Clock;
use crate::model::{Account, AccountId};
use crate::platform::NetworkMonitor;
use crate::server::DownloadSource;
use crate::session::SignOutHook;
pub use crate::store::downloads::{
    CollectionKind, DownloadCollection, DownloadState, DownloadSummary, FailedDownload,
};
use crate::store::{Store, StoreError, Topic};
use engine::{ActiveDownload, DownloadEngine, EngineResult};
use quality::DownloadQuality;
use storage::{DownloadStorage, LocalCovers};
use transport::DownloadTransport;

/// Settings keys; the same names the Android app stores.
pub const QUALITY_KEY: &str = "download_quality";
pub const WIFI_ONLY_KEY: &str = "download_wifi_only";

const RETRY_FIRST: Duration = Duration::from_secs(30);
const RETRY_MAX: Duration = Duration::from_secs(30 * 60);

/// Whether a collection is downloaded, and how many of its songs are on disk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CollectionStatus {
    pub downloaded: bool,
    pub total: u32,
    pub done: u32,
}

impl CollectionStatus {
    pub fn complete(&self) -> bool {
        self.downloaded && self.done >= self.total
    }
}

/// The signed-in account's songs that have a download, kept in memory for lookups that cannot
/// wait for the database.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DownloadedSongs {
    states: HashMap<String, DownloadState>,
    files: HashMap<String, PathBuf>,
}

impl DownloadedSongs {
    pub fn state(&self, track_id: &str) -> Option<DownloadState> {
        self.states.get(track_id).copied()
    }

    pub fn states(&self) -> &HashMap<String, DownloadState> {
        &self.states
    }

    /// The ids of the songs whose download is done.
    pub fn downloaded_ids(&self) -> HashSet<String> {
        self.files.keys().cloned().collect()
    }

    /// Where the done download of `track_id` is stored; the file may have gone since.
    pub fn file(&self, track_id: &str) -> Option<&Path> {
        self.files.get(track_id).map(PathBuf::as_path)
    }
}

/// The signed-in account's downloads. The user picks collections (albums, playlists,
/// Favourites); the songs they include are worked out from the library, so a downloaded
/// playlist follows its changes on every sync. A song stays downloaded while any downloaded
/// collection includes it.
///
/// Songs download while the app is open, the network is connected and, with the Wi-Fi only
/// setting, the connection is not known to be something else. On sign-in the database is checked
/// against the files on disk: missing files are downloaded again and files that belong to
/// nothing are deleted. Cheap to clone.
#[derive(Clone)]
pub struct Downloads {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    storage: DownloadStorage,
    engine: Arc<DownloadEngine>,
    covers: Arc<LocalCovers>,
    network: Arc<dyn NetworkMonitor>,
    clock: Arc<dyn Clock>,
    account: watch::Sender<Option<AccountId>>,
    songs: watch::Sender<Arc<DownloadedSongs>>,
    /// Held while rows and files are brought in step, so two passes never interleave.
    upkeep: tokio::sync::Mutex<()>,
    runner: Mutex<Option<JoinHandle<()>>>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(runner) = lock(&self.runner).take() {
            runner.abort();
        }
        for task in lock(&self.tasks).drain(..) {
            task.abort();
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Downloads {
    /// Follows `accounts` (the session's signed-in account). Must be called within a Tokio
    /// runtime.
    pub fn new(
        store: Store,
        storage: DownloadStorage,
        source: Arc<dyn DownloadSource>,
        transport: Arc<dyn DownloadTransport>,
        network: Arc<dyn NetworkMonitor>,
        clock: Arc<dyn Clock>,
        accounts: watch::Receiver<Option<Account>>,
    ) -> Self {
        let covers = Arc::new(LocalCovers::new(storage.clone()));
        let engine = Arc::new(DownloadEngine::new(
            store.clone(),
            storage.clone(),
            source,
            transport,
            covers.clone(),
        ));
        let inner = Arc::new(Inner {
            store,
            storage,
            engine,
            covers,
            network,
            clock,
            account: watch::channel(None).0,
            songs: watch::channel(Arc::default()).0,
            upkeep: tokio::sync::Mutex::new(()),
            runner: Mutex::new(None),
            tasks: Mutex::new(Vec::new()),
        });
        let tasks = vec![
            tokio::spawn(follow_account(Arc::downgrade(&inner), accounts)),
            tokio::spawn(follow_songs(Arc::downgrade(&inner))),
        ];
        *lock(&inner.tasks) = tasks;
        Self { inner }
    }

    /// The signed-in account's download states and files; updated whenever they change.
    pub fn songs(&self) -> watch::Receiver<Arc<DownloadedSongs>> {
        self.inner.songs.subscribe()
    }

    /// The ids of the signed-in account's downloaded songs.
    pub fn downloaded_ids(&self) -> HashSet<String> {
        self.inner.songs.borrow().downloaded_ids()
    }

    /// The downloaded file of the signed-in account's song, when it is on disk.
    pub fn local_file(&self, track_id: &str) -> Option<PathBuf> {
        let file = self.inner.songs.borrow().file(track_id)?.to_path_buf();
        file.is_file().then_some(file)
    }

    /// The downloaded cover of an item, at whatever size the server sent it.
    pub fn cover_file(&self, item_id: &str, tag: &str) -> Option<PathBuf> {
        self.inner.covers.file(item_id, tag)
    }

    /// Songs downloading right now, by track id.
    pub fn active(&self) -> watch::Receiver<HashMap<String, ActiveDownload>> {
        self.inner.engine.active()
    }

    pub async fn status(
        &self,
        account: AccountId,
        kind: CollectionKind,
        id: &str,
    ) -> Result<CollectionStatus, StoreError> {
        let store = &self.inner.store;
        let downloaded = store.is_collection_downloaded(account, kind, id).await?;
        let progress = store.collection_progress(account, kind, id).await?;
        Ok(CollectionStatus {
            downloaded,
            total: progress.total,
            done: progress.done,
        })
    }

    pub async fn summary(&self, account: AccountId) -> Result<DownloadSummary, StoreError> {
        self.inner.store.download_summary(account).await
    }

    pub async fn failed(&self, account: AccountId) -> Result<Vec<FailedDownload>, StoreError> {
        self.inner.store.failed_downloads(account).await
    }

    pub async fn collections(
        &self,
        account: AccountId,
    ) -> Result<Vec<DownloadCollection>, StoreError> {
        self.inner.store.collections(account).await
    }

    /// `id` is ignored for Favourites.
    pub async fn set_downloaded(
        &self,
        account: AccountId,
        kind: CollectionKind,
        id: &str,
        on: bool,
    ) -> Result<(), StoreError> {
        let store = &self.inner.store;
        if on {
            store
                .add_collection(account, kind, id, self.inner.clock.now_ms())
                .await?;
        } else {
            store.remove_collection(account, kind, id).await?;
        }
        self.inner.reconcile(account).await;
        Ok(())
    }

    /// Forgets every download of the account and deletes its files.
    pub async fn remove_all(&self, account: AccountId) -> Result<(), StoreError> {
        let inner = &self.inner;
        let _upkeep = inner.upkeep.lock().await;
        inner.cancel_runner().await;
        inner.store.remove_all_downloads(account).await?;
        let (storage, covers) = (inner.storage.clone(), inner.covers.clone());
        let deleted = tokio::task::spawn_blocking(move || {
            let deleted = storage.delete_account(account);
            covers.load(account);
            deleted
        })
        .await?;
        if let Err(e) = deleted {
            tracing::warn!("couldn't delete downloaded files: {e}");
        }
        Ok(())
    }

    /// Tries every failed song again, however often it failed.
    pub async fn retry_failed(&self, account: AccountId) -> Result<(), StoreError> {
        self.inner.store.requeue_all_failed(account).await?;
        self.inner.schedule(account, true);
        Ok(())
    }

    pub async fn quality(&self) -> Result<DownloadQuality, StoreError> {
        let stored = self.inner.store.get_setting(QUALITY_KEY).await?;
        Ok(DownloadQuality::from_stored(stored.as_deref()))
    }

    /// Applies to songs downloaded from now on.
    pub async fn set_quality(&self, quality: DownloadQuality) -> Result<(), StoreError> {
        self.inner
            .store
            .set_setting(QUALITY_KEY, quality.as_str())
            .await
    }

    pub async fn wifi_only(&self) -> Result<bool, StoreError> {
        Ok(wifi_only(&self.inner.store).await)
    }

    pub async fn set_wifi_only(&self, on: bool) -> Result<(), StoreError> {
        self.inner
            .store
            .set_setting(WIFI_ONLY_KEY, if on { "true" } else { "false" })
            .await
    }

    pub async fn free_bytes(&self) -> io::Result<u64> {
        let storage = self.inner.storage.clone();
        tokio::task::spawn_blocking(move || storage.free_bytes())
            .await
            .map_err(io::Error::other)?
    }

    /// Queues the songs downloaded collections include, deletes the ones nothing includes, and
    /// starts downloading. Call it after every sync. Failures are logged, not returned.
    pub async fn reconcile(&self, account: AccountId) {
        self.inner.reconcile(account).await;
    }

    /// Stops downloading for the account and deletes its download folder; register it with the
    /// session's sign-out hooks.
    pub fn sign_out_hook(&self) -> SignOutHook {
        let inner = Arc::downgrade(&self.inner);
        Arc::new(move |account| {
            let inner = inner.clone();
            Box::pin(async move {
                if let Some(inner) = inner.upgrade() {
                    inner.signed_out(account).await;
                }
            })
        })
    }
}

impl Inner {
    fn is_current(&self, account: AccountId) -> bool {
        *self.account.borrow() == Some(account)
    }

    async fn reconcile(&self, account: AccountId) {
        if let Err(e) = self.try_reconcile(account).await {
            tracing::warn!("download upkeep failed: {e}");
        }
    }

    async fn try_reconcile(&self, account: AccountId) -> Result<(), StoreError> {
        {
            let _upkeep = self.upkeep.lock().await;
            let removed = self.store.reconcile_downloads(account).await?;
            if !removed.is_empty() {
                let removed: HashSet<String> = removed.into_iter().collect();
                let storage = self.storage.clone();
                tokio::task::spawn_blocking(move || {
                    for file in storage.song_files(account) {
                        if DownloadStorage::track_id_of(&file)
                            .is_some_and(|id| removed.contains(&id))
                        {
                            let _ = std::fs::remove_file(&file);
                        }
                    }
                })
                .await?;
                self.delete_unused_covers(account).await?;
            }
        }
        if self.has_work(account).await? {
            self.schedule(account, false);
        }
        Ok(())
    }

    async fn has_work(&self, account: AccountId) -> Result<bool, StoreError> {
        let summary = self.store.download_summary(account).await?;
        Ok(summary.queued + summary.downloading > 0 || self.engine.has_retryable(account).await?)
    }

    /// Starts the engine for the signed-in `account` unless it is already running or waiting.
    /// With `restart`, a running or waiting engine starts over.
    fn schedule(&self, account: AccountId, restart: bool) {
        if !self.is_current(account) {
            return;
        }
        let mut runner = lock(&self.runner);
        if !restart && runner.as_ref().is_some_and(|r| !r.is_finished()) {
            return;
        }
        let previous = runner.take();
        if let Some(previous) = &previous {
            previous.abort();
        }
        let (engine, store, network) = (
            self.engine.clone(),
            self.store.clone(),
            self.network.clone(),
        );
        *runner = Some(tokio::spawn(async move {
            // Two runs must never write the same files.
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            run_downloads(engine, store, network, account).await;
        }));
    }

    async fn cancel_runner(&self) {
        let runner = lock(&self.runner).take();
        if let Some(runner) = runner {
            runner.abort();
            let _ = runner.await;
        }
    }

    async fn start_up(&self, account: AccountId) {
        if let Err(e) = self.check_files(account).await {
            tracing::warn!("couldn't check downloaded files: {e}");
        }
        self.reconcile(account).await;
    }

    /// Queues again the done songs whose file is missing or the wrong size, and deletes files
    /// and covers that belong to nothing.
    async fn check_files(&self, account: AccountId) -> Result<(), StoreError> {
        let _upkeep = self.upkeep.lock().await;
        let known = self.store.account_ids().await?;
        let rows = self.store.all_downloads(account).await?;
        let (storage, covers) = (self.storage.clone(), self.covers.clone());
        let missing = tokio::task::spawn_blocking(move || {
            storage.delete_accounts_except(&known);
            covers.load(account);
            let dir = storage.account_dir(account);
            let missing: Vec<String> = rows
                .iter()
                .filter(|r| {
                    r.state == DownloadState::Done
                        && match (&r.file_name, r.size_bytes) {
                            (Some(name), Some(size)) => !std::fs::metadata(dir.join(name))
                                .is_ok_and(|m| m.len() as i64 == size),
                            _ => true,
                        }
                })
                .map(|r| r.track_id.clone())
                .collect();
            let by_id: HashMap<&str, _> = rows.iter().map(|r| (r.track_id.as_str(), r)).collect();
            for file in storage.song_files(account) {
                let row = DownloadStorage::track_id_of(&file)
                    .and_then(|id| by_id.get(id.as_str()).copied());
                let name = file.file_name().and_then(|n| n.to_str());
                // A song still downloading keeps its partial files; a finished one keeps only its own file.
                let belongs = row.is_some_and(|r| {
                    r.state != DownloadState::Done || name == r.file_name.as_deref()
                });
                if !belongs {
                    let _ = std::fs::remove_file(&file);
                }
            }
            missing
        })
        .await?;
        self.store.requeue_downloads(account, missing).await?;
        self.delete_unused_covers(account).await
    }

    async fn delete_unused_covers(&self, account: AccountId) -> Result<(), StoreError> {
        let used: HashSet<String> = self
            .store
            .cover_keys(account)
            .await?
            .iter()
            .map(|k| DownloadStorage::cover_name(&k.item_id, &k.tag))
            .collect();
        let (storage, covers) = (self.storage.clone(), self.covers.clone());
        tokio::task::spawn_blocking(move || {
            for file in storage.cover_files(account) {
                let Some(name) = file.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if !used.contains(name) {
                    let _ = std::fs::remove_file(&file);
                    covers.removed(account, name);
                }
            }
        })
        .await?;
        Ok(())
    }

    async fn signed_out(&self, account: AccountId) {
        let _upkeep = self.upkeep.lock().await;
        if self.is_current(account) {
            self.cancel_runner().await;
            self.covers.clear();
            self.account.send_replace(None);
        }
        let storage = self.storage.clone();
        match tokio::task::spawn_blocking(move || storage.delete_account(account)).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!("couldn't delete downloaded files: {e}"),
            Err(e) => tracing::warn!("couldn't delete downloaded files: {e}"),
        }
    }

    async fn load_songs(&self, account: AccountId) -> Result<DownloadedSongs, StoreError> {
        let states = self.store.download_states(account).await?;
        let dir = self.storage.account_dir(account);
        let files = self
            .store
            .done_files(account)
            .await?
            .into_iter()
            .map(|(id, name)| (id, dir.join(name)))
            .collect();
        Ok(DownloadedSongs { states, files })
    }
}

/// Reacts to sign-in and sign-out. Holds the service only while it works, so dropping every
/// handle stops it.
async fn follow_account(inner: Weak<Inner>, mut accounts: watch::Receiver<Option<Account>>) {
    let mut current = None;
    let mut first = true;
    loop {
        let id = accounts.borrow_and_update().as_ref().map(|a| a.id);
        if first || id != current {
            first = false;
            current = id;
            let Some(inner) = inner.upgrade() else {
                return;
            };
            inner.account.send_replace(id);
            match id {
                Some(id) => inner.start_up(id).await,
                None => {
                    inner.cancel_runner().await;
                    inner.covers.clear();
                }
            }
        }
        if accounts.changed().await.is_err() {
            return;
        }
    }
}

/// Keeps [`DownloadedSongs`] in step with the database.
async fn follow_songs(inner: Weak<Inner>) {
    let Some(strong) = inner.upgrade() else {
        return;
    };
    let mut account_rx = strong.account.subscribe();
    let mut changes = strong.store.changes(Topic::Downloads);
    drop(strong);
    loop {
        let Some(strong) = inner.upgrade() else {
            return;
        };
        let account = *account_rx.borrow_and_update();
        changes.mark_unchanged();
        let songs = match account {
            Some(account) => strong.load_songs(account).await,
            None => Ok(DownloadedSongs::default()),
        };
        match songs {
            Ok(songs) if *strong.account.borrow() == account => {
                strong.songs.send_replace(Arc::new(songs));
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("couldn't read download states: {e}"),
        }
        drop(strong);
        tokio::select! {
            changed = account_rx.changed() => if changed.is_err() { return },
            changed = changes.changed() => if changed.is_err() { return },
        }
    }
}

/// Runs the engine whenever the network allows it, until nothing is left to retry; waits
/// longer after each run that left songs to retry.
async fn run_downloads(
    engine: Arc<DownloadEngine>,
    store: Store,
    network: Arc<dyn NetworkMonitor>,
    account: AccountId,
) {
    let mut wait = RETRY_FIRST;
    loop {
        network_allows(&store, network.as_ref(), true).await;
        let result = tokio::select! {
            result = engine.run(account) => Some(result),
            () = network_allows(&store, network.as_ref(), false) => None,
        };
        match result {
            // Stopped part-way; the next run resumes the partial files.
            None => continue,
            Some(Ok(EngineResult::Finished)) => return,
            Some(Ok(EngineResult::RetryLater)) => {}
            Some(Err(e)) => tracing::warn!("downloads stopped: {e}"),
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(RETRY_MAX);
    }
}

async fn wifi_only(store: &Store) -> bool {
    matches!(store.get_setting(WIFI_ONLY_KEY).await, Ok(Some(v)) if v == "true")
}

/// Resolves once whether downloads may run equals `allowed`.
async fn network_allows(store: &Store, network: &dyn NetworkMonitor, allowed: bool) {
    let mut connected = network.connected();
    let mut on_wifi = network.on_wifi();
    let mut settings = store.changes(Topic::Settings);
    loop {
        let is_connected = *connected.borrow_and_update();
        let wifi = *on_wifi.borrow_and_update();
        settings.mark_unchanged();
        let now = is_connected && (wifi != Some(false) || !wifi_only(store).await);
        if now == allowed {
            return;
        }
        tokio::select! {
            () = changed(&mut connected) => {}
            () = changed(&mut on_wifi) => {}
            () = changed(&mut settings) => {}
        }
    }
}

/// Like `Receiver::changed`, but a closed channel never changes again.
async fn changed<T>(rx: &mut watch::Receiver<T>) {
    if rx.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::FakeClock;
    use crate::model::{AccountKind, Session};
    use futures::StreamExt;
    use transport::DownloadResponse;

    struct FakeNetwork {
        connected: watch::Sender<bool>,
        on_wifi: watch::Sender<Option<bool>>,
    }

    impl NetworkMonitor for FakeNetwork {
        fn connected(&self) -> watch::Receiver<bool> {
            self.connected.subscribe()
        }
        fn on_wifi(&self) -> watch::Receiver<Option<bool>> {
            self.on_wifi.subscribe()
        }
    }

    struct FakeSource;

    impl DownloadSource for FakeSource {
        fn song_url(&self, track_id: &str, _quality: DownloadQuality) -> Option<String> {
            Some(track_id.to_owned())
        }
        fn cover_url(&self, item_id: &str, _tag: &str) -> Option<String> {
            Some(item_id.to_owned())
        }
        fn headers(&self) -> Vec<(String, String)> {
            Vec::new()
        }
    }

    /// Answers every song with three bytes.
    struct FakeServer;

    #[async_trait::async_trait]
    impl DownloadTransport for FakeServer {
        async fn open(
            &self,
            _url: &str,
            _headers: &[(String, String)],
            _from_byte: u64,
        ) -> io::Result<DownloadResponse> {
            Ok(DownloadResponse {
                status: 200,
                range_start: None,
                total_bytes: Some(3),
                body: futures::stream::iter([Ok(vec![1, 2, 3])]).boxed(),
            })
        }
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        store: Store,
        account: Account,
        storage: DownloadStorage,
        network: Arc<FakeNetwork>,
        accounts: watch::Sender<Option<Account>>,
    }

    impl Fixture {
        /// An account whose album `al` holds songs `a` and `b`; the network starts down.
        async fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::open_in_memory().unwrap();
            let id = store
                .upsert_account(
                    AccountKind::Jellyfin,
                    &Session {
                        server_id: "srv".into(),
                        server_url: "http://h".into(),
                        server_name: "Home".into(),
                        user_id: "u".into(),
                        user_name: "Ann".into(),
                    },
                )
                .await
                .unwrap();
            store
                .call(move |c| {
                    c.execute_batch(&format!(
                        "INSERT INTO tracks (account_id, id, name, album_id, artist_names, is_favorite) VALUES
                           ({id}, 'a', 'A', 'al', 'X', 0), ({id}, 'b', 'B', 'al', 'X', 0);
                         INSERT INTO download_collections VALUES ({id}, 'album', 'al', 1);"
                    ))
                })
                .await
                .unwrap();
            let account = store.account(id).await.unwrap().unwrap();
            Self {
                storage: DownloadStorage::new(dir.path()),
                _dir: dir,
                store,
                account,
                network: Arc::new(FakeNetwork {
                    connected: watch::channel(false).0,
                    on_wifi: watch::channel(None).0,
                }),
                accounts: watch::channel(None).0,
            }
        }

        fn downloads(&self) -> Downloads {
            Downloads::new(
                self.store.clone(),
                self.storage.clone(),
                Arc::new(FakeSource),
                Arc::new(FakeServer),
                self.network.clone(),
                Arc::new(FakeClock::new(5)),
                self.accounts.subscribe(),
            )
        }

        fn sign_in(&self) {
            self.accounts.send_replace(Some(self.account.clone()));
        }

        async fn state(&self, track_id: &str) -> Option<DownloadState> {
            self.store
                .download_states(self.account.id)
                .await
                .unwrap()
                .get(track_id)
                .copied()
        }
    }

    async fn eventually<F, Fut>(what: &str, mut check: F)
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = bool>,
    {
        for _ in 0..300 {
            if check().await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never happened: {what}");
    }

    #[tokio::test]
    async fn sign_in_checks_files_against_the_database() {
        let f = &Fixture::new().await;
        let a = f.account.id;
        f.store
            .call(move |c| {
                c.execute_batch(&format!(
                    "INSERT INTO downloads (account_id, track_id, state, file_name, size_bytes, quality) VALUES
                       ({a}, 'a', 'done', 'a.orig', 3, 'Original'),
                       ({a}, 'b', 'done', 'b.orig', 3, 'Original');"
                ))
            })
            .await
            .unwrap();
        let dir = &f.storage.account_dir(a);
        std::fs::create_dir_all(f.storage.covers_dir(a)).unwrap();
        std::fs::write(dir.join("a.orig"), [1, 2, 3]).unwrap();
        std::fs::write(dir.join("b.orig"), [1]).unwrap();
        std::fs::write(dir.join("stray.orig"), [1]).unwrap();
        std::fs::write(f.storage.cover_file(a, "x", "y"), [1]).unwrap();
        std::fs::create_dir_all(f.storage.account_dir(a + 100)).unwrap();
        let downloads = &f.downloads();

        f.sign_in();

        eventually("b is queued again", || async move {
            f.state("b").await == Some(DownloadState::Queued)
        })
        .await;
        eventually("strays are deleted", || async move {
            !dir.join("stray.orig").exists()
        })
        .await;
        assert_eq!(f.state("a").await, Some(DownloadState::Done));
        assert!(dir.join("a.orig").exists());
        assert!(!f.storage.cover_file(a, "x", "y").exists());
        assert!(!f.storage.account_dir(a + 100).exists());
        eventually("a is known as downloaded", || async move {
            downloads.downloaded_ids() == HashSet::from(["a".to_string()])
        })
        .await;
        assert_eq!(downloads.local_file("a"), Some(dir.join("a.orig")));
        assert_eq!(downloads.local_file("b"), None);
    }

    #[tokio::test]
    async fn removing_a_collection_deletes_its_files() {
        let f = &Fixture::new().await;
        let downloads = f.downloads();
        f.sign_in();
        f.network.connected.send_replace(true);
        eventually("a is downloaded", || async move {
            f.state("a").await == Some(DownloadState::Done)
        })
        .await;
        let file = f
            .storage
            .song_file(f.account.id, "a", DownloadQuality::Original);
        assert!(file.exists());

        downloads
            .set_downloaded(f.account.id, CollectionKind::Album, "al", false)
            .await
            .unwrap();

        assert_eq!(f.state("a").await, None);
        assert!(!file.exists());
    }

    #[tokio::test]
    async fn wifi_only_downloads_wait_for_wifi() {
        let f = &Fixture::new().await;
        f.store.set_setting(WIFI_ONLY_KEY, "true").await.unwrap();
        f.network.connected.send_replace(true);
        f.network.on_wifi.send_replace(Some(false));
        let _downloads = f.downloads();
        f.sign_in();

        eventually("a is queued", || async move {
            f.state("a").await == Some(DownloadState::Queued)
        })
        .await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(f.state("a").await, Some(DownloadState::Queued));

        f.network.on_wifi.send_replace(Some(true));

        eventually("a is downloaded", || async move {
            f.state("a").await == Some(DownloadState::Done)
        })
        .await;
    }

    #[tokio::test]
    async fn signing_out_deletes_the_account_folder() {
        let f = &Fixture::new().await;
        let downloads = f.downloads();
        f.sign_in();
        let dir = f.storage.account_dir(f.account.id);
        std::fs::create_dir_all(&dir).unwrap();
        eventually("a is queued", || async move {
            f.state("a").await == Some(DownloadState::Queued)
        })
        .await;

        downloads.sign_out_hook()(f.account.id).await;

        assert!(!dir.exists());
    }
}
