use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;

use super::QUALITY_KEY;
use super::quality::DownloadQuality;
use super::storage::{DownloadStorage, LocalCovers};
use super::transport::DownloadTransport;
use crate::model::AccountId;
use crate::server::DownloadSource;
use crate::store::downloads::QueuedDownload;
use crate::store::{Store, StoreError};

pub const PARALLEL: usize = 3;
pub const MAX_ATTEMPTS: u32 = 8;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(500);

/// A song being downloaded right now. `total_bytes` is `None` when the server doesn't say, as
/// with converted songs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveDownload {
    pub track_id: String,
    pub name: String,
    pub bytes: u64,
    pub total_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineResult {
    /// Nothing is left to download, apart from songs that failed too often to retry on their own.
    Finished,
    /// Some songs failed and should be tried again later.
    RetryLater,
}

/// Why an attempt failed, in words for the user.
struct Failure {
    reason: String,
    retryable: bool,
}

impl Failure {
    fn retryable(reason: &str) -> Self {
        Self {
            reason: reason.to_owned(),
            retryable: true,
        }
    }
}

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        let reason = if e.kind() == io::ErrorKind::StorageFull {
            "Not enough storage."
        } else {
            "The connection was lost."
        };
        Self::retryable(reason)
    }
}

/// Empties the active map when a run ends, however it ends.
struct ClearActive<'a>(&'a watch::Sender<HashMap<String, ActiveDownload>>);

impl Drop for ClearActive<'_> {
    fn drop(&mut self) {
        self.0.send_replace(HashMap::new());
    }
}

/// Downloads an account's queued songs, [`PARALLEL`] at a time, then their cover art.
///
/// Each song is written to a `.part` file that a later attempt resumes from, and is renamed to
/// its final name only once its size matches what the server announced. A song that fails goes
/// back in the queue on the next run, until it has failed [`MAX_ATTEMPTS`] times in a row.
pub struct DownloadEngine {
    store: Store,
    storage: DownloadStorage,
    source: Arc<dyn DownloadSource>,
    transport: Arc<dyn DownloadTransport>,
    covers: Arc<LocalCovers>,
    active: watch::Sender<HashMap<String, ActiveDownload>>,
    claim: tokio::sync::Mutex<()>,
}

impl DownloadEngine {
    pub fn new(
        store: Store,
        storage: DownloadStorage,
        source: Arc<dyn DownloadSource>,
        transport: Arc<dyn DownloadTransport>,
        covers: Arc<LocalCovers>,
    ) -> Self {
        Self {
            store,
            storage,
            source,
            transport,
            covers,
            active: watch::channel(HashMap::new()).0,
            claim: tokio::sync::Mutex::new(()),
        }
    }

    /// Songs downloading right now, by track id.
    pub fn active(&self) -> watch::Receiver<HashMap<String, ActiveDownload>> {
        self.active.subscribe()
    }

    /// Runs until the queue is empty. Only one run per account may go at a time.
    pub async fn run(&self, account: AccountId) -> Result<EngineResult, StoreError> {
        self.store.reset_interrupted(account).await?;
        self.store.requeue_retryable(account, MAX_ATTEMPTS).await?;
        let quality =
            DownloadQuality::from_stored(self.store.get_setting(QUALITY_KEY).await?.as_deref());
        let _ = tokio::fs::create_dir_all(self.storage.account_dir(account)).await;
        {
            let _clear = ClearActive(&self.active);
            let workers = (0..PARALLEL).map(|_| self.work(account, quality));
            for result in futures::future::join_all(workers).await {
                result?;
            }
        }
        self.download_covers(account).await?;
        Ok(if self.has_retryable(account).await? {
            EngineResult::RetryLater
        } else {
            EngineResult::Finished
        })
    }

    /// Whether some failed songs are still to be tried again.
    pub async fn has_retryable(&self, account: AccountId) -> Result<bool, StoreError> {
        Ok(self.store.retryable_count(account, MAX_ATTEMPTS).await? > 0)
    }

    async fn work(&self, account: AccountId, quality: DownloadQuality) -> Result<(), StoreError> {
        while let Some(song) = self.claim_next(account).await? {
            self.download(account, song, quality).await?;
        }
        Ok(())
    }

    async fn claim_next(&self, account: AccountId) -> Result<Option<QueuedDownload>, StoreError> {
        let _claim = self.claim.lock().await;
        loop {
            let Some(next) = self.store.next_queued(account).await? else {
                return Ok(None);
            };
            if self.store.mark_downloading(account, &next.track_id).await? {
                return Ok(Some(next));
            }
        }
    }

    fn set_active(&self, song: &QueuedDownload, bytes: u64, total_bytes: Option<u64>) {
        self.active.send_modify(|active| {
            active.insert(
                song.track_id.clone(),
                ActiveDownload {
                    track_id: song.track_id.clone(),
                    name: song.name.clone(),
                    bytes,
                    total_bytes,
                },
            );
        });
    }

    async fn download(
        &self,
        account: AccountId,
        song: QueuedDownload,
        quality: DownloadQuality,
    ) -> Result<(), StoreError> {
        let file = self.storage.song_file(account, &song.track_id, quality);
        let part = DownloadStorage::part_file(&file);
        let started_at = file_len(&part).await;
        self.set_active(&song, started_at, None);
        let fetched = async {
            let url = self.source.song_url(&song.track_id, quality);
            let size = self
                .fetch(url, &part, |bytes, total| {
                    self.set_active(&song, bytes, total)
                })
                .await?;
            move_into_place(&part, &file).await?;
            Ok::<u64, Failure>(size)
        }
        .await;
        match fetched {
            Ok(size) => {
                let name = file
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                let kept = self
                    .store
                    .mark_done(account, &song.track_id, name, size as i64, quality)
                    .await?;
                if !kept {
                    // The song was removed from downloads while it downloaded.
                    let _ = tokio::fs::remove_file(&file).await;
                }
            }
            Err(failure) => {
                let progressed = file_len(&part).await > started_at;
                let attempts = if !failure.retryable {
                    MAX_ATTEMPTS
                } else if progressed {
                    1
                } else {
                    song.attempts + 1
                };
                self.store
                    .mark_failed(account, &song.track_id, attempts, &failure.reason)
                    .await?;
            }
        }
        self.active.send_modify(|active| {
            active.remove(&song.track_id);
        });
        Ok(())
    }

    /// Downloads `url` into `part`, resuming from what it already holds. Returns the file's
    /// size once it is complete. `on_progress` gets the bytes written so far and the total,
    /// when known.
    async fn fetch(
        &self,
        url: Option<String>,
        part: &Path,
        mut on_progress: impl FnMut(u64, Option<u64>) + Send,
    ) -> Result<u64, Failure> {
        let url = url.ok_or_else(|| Failure::retryable("Signed out."))?;
        if let Some(parent) = part.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let offset = file_len(part).await;
        let mut response = self
            .transport
            .open(&url, &self.source.headers(), offset)
            .await?;
        let resume = resumes(response.status, response.range_start, part, offset).await?;
        let total = response.total_bytes;
        let mut written = if resume { offset } else { 0 };
        let mut out = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resume)
            .truncate(!resume)
            .open(part)
            .await?;
        let mut last_report = Instant::now();
        let streamed: Result<(), io::Error> = async {
            while let Some(chunk) = response.body.next().await {
                let chunk = chunk?;
                out.write_all(&chunk).await?;
                written += chunk.len() as u64;
                if last_report.elapsed() >= PROGRESS_INTERVAL {
                    on_progress(written, total);
                    last_report = Instant::now();
                }
            }
            Ok(())
        }
        .await;
        // What was written before a failure stays in the part for the next attempt.
        let flushed = out.flush().await;
        streamed?;
        flushed?;
        out.sync_all().await?;
        drop(out);
        complete_size(part, total).await
    }

    /// Cover art is a nice-to-have: one that fails is tried again on the next run.
    async fn download_covers(&self, account: AccountId) -> Result<(), StoreError> {
        for key in self.store.cover_keys(account).await? {
            let file = self.storage.cover_file(account, &key.item_id, &key.tag);
            if tokio::fs::try_exists(&file).await.unwrap_or(false) {
                continue;
            }
            let part = DownloadStorage::part_file(&file);
            let _ = tokio::fs::remove_file(&part).await;
            let url = self.source.cover_url(&key.item_id, &key.tag);
            let fetched = async {
                self.fetch(url, &part, |_, _| {}).await?;
                move_into_place(&part, &file).await
            }
            .await;
            match fetched {
                Ok(()) => self.covers.added(account, &key.item_id, &key.tag),
                Err(_) => {
                    let _ = tokio::fs::remove_file(&part).await;
                }
            }
        }
        Ok(())
    }
}

async fn file_len(path: &Path) -> u64 {
    tokio::fs::metadata(path)
        .await
        .map(|m| m.len())
        .unwrap_or(0)
}

/// Whether an answer with `status` and `range_start` continues `part` from `offset` rather than
/// sending the whole file; fails when it is unusable.
async fn resumes(
    status: u16,
    range_start: Option<u64>,
    part: &Path,
    offset: u64,
) -> Result<bool, Failure> {
    match status {
        206 => {
            if range_start != Some(offset) {
                let _ = tokio::fs::remove_file(part).await;
                return Err(Failure::retryable(
                    "The server sent the wrong part of the file.",
                ));
            }
            Ok(true)
        }
        200..=299 => Ok(false),
        416 => {
            // The part is already as long as the file, or longer: start over.
            let _ = tokio::fs::remove_file(part).await;
            Err(Failure::retryable("The download has to start over."))
        }
        404 => Err(Failure {
            reason: "The song is no longer on the server.".into(),
            retryable: false,
        }),
        401 | 403 => Err(Failure::retryable("The server refused the download.")),
        status => Err(Failure::retryable(&format!(
            "The server answered {status}."
        ))),
    }
}

/// The size of the downloaded `part`, checked against the announced `total`; fails when it is
/// incomplete.
async fn complete_size(part: &Path, total: Option<u64>) -> Result<u64, Failure> {
    let size = file_len(part).await;
    if let Some(total) = total
        && size != total
    {
        if size > total {
            let _ = tokio::fs::remove_file(part).await;
        }
        return Err(Failure::retryable("The download was cut short."));
    }
    if size == 0 {
        let _ = tokio::fs::remove_file(part).await;
        return Err(Failure::retryable("The server sent an empty file."));
    }
    Ok(size)
}

/// Replaces `file` with the finished `part`.
async fn move_into_place(part: &Path, file: &Path) -> Result<(), Failure> {
    let _ = tokio::fs::remove_file(file).await;
    tokio::fs::rename(part, file)
        .await
        .map_err(|_| Failure::retryable("Couldn't save the file."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloads::transport::DownloadResponse;
    use crate::model::{AccountKind, Session};
    use crate::store::downloads::DownloadState;
    use futures::future::BoxFuture;
    use std::sync::Mutex;

    const SONG_LEN: usize = 300_000;
    const CHUNK: usize = 64 * 1024;

    fn song() -> Vec<u8> {
        (0..SONG_LEN).map(|i| (i % 251) as u8).collect()
    }

    struct FakeSource;

    impl DownloadSource for FakeSource {
        fn song_url(&self, track_id: &str, _quality: DownloadQuality) -> Option<String> {
            Some(format!("song/{track_id}"))
        }
        fn cover_url(&self, item_id: &str, _tag: &str) -> Option<String> {
            Some(format!("cover/{item_id}"))
        }
        fn headers(&self) -> Vec<(String, String)> {
            vec![("Authorization".into(), "token".into())]
        }
    }

    type OnRequest = Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>;

    /// Serves `files`, with or without Range support, and can cut the connection short.
    struct FakeServer {
        files: Mutex<HashMap<String, Vec<u8>>>,
        supports_ranges: Mutex<bool>,
        drop_after_bytes: Mutex<Option<usize>>,
        announce_bytes: Mutex<Option<u64>>,
        fail: Mutex<bool>,
        on_request: Mutex<Option<OnRequest>>,
        requested_from: Mutex<Vec<u64>>,
    }

    impl Default for FakeServer {
        fn default() -> Self {
            Self {
                files: Mutex::default(),
                supports_ranges: Mutex::new(true),
                drop_after_bytes: Mutex::default(),
                announce_bytes: Mutex::default(),
                fail: Mutex::default(),
                on_request: Mutex::default(),
                requested_from: Mutex::default(),
            }
        }
    }

    #[async_trait::async_trait]
    impl DownloadTransport for FakeServer {
        async fn open(
            &self,
            url: &str,
            _headers: &[(String, String)],
            from_byte: u64,
        ) -> io::Result<DownloadResponse> {
            if *self.fail.lock().unwrap() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "timeout"));
            }
            let on_request = self.on_request.lock().unwrap().take();
            if let Some(on_request) = on_request {
                on_request().await;
            }
            if from_byte > 0 {
                self.requested_from.lock().unwrap().push(from_byte);
            }
            let Some(file) = self.files.lock().unwrap().get(url).cloned() else {
                return Ok(DownloadResponse {
                    status: 404,
                    range_start: None,
                    total_bytes: None,
                    body: futures::stream::empty().boxed(),
                });
            };
            let total = self
                .announce_bytes
                .lock()
                .unwrap()
                .unwrap_or(file.len() as u64);
            let partial = *self.supports_ranges.lock().unwrap() && from_byte > 0;
            let skip = if partial { from_byte as usize } else { 0 };
            let body = file[skip..].to_vec();
            let limit = self
                .drop_after_bytes
                .lock()
                .unwrap()
                .map(|after| after - skip);
            let mut chunks: Vec<io::Result<Vec<u8>>> = body
                .chunks(CHUNK)
                .scan(0usize, |sent, chunk| {
                    let allowed = limit.map_or(chunk.len(), |l| chunk.len().min(l - *sent));
                    *sent += allowed;
                    Some(chunk[..allowed].to_vec())
                })
                .take_while(|c| !c.is_empty())
                .map(Ok)
                .collect();
            if limit.is_some_and(|l| l < body.len()) {
                chunks.push(Err(io::Error::new(
                    io::ErrorKind::ConnectionReset,
                    "connection reset",
                )));
            }
            Ok(DownloadResponse {
                status: if partial { 206 } else { 200 },
                range_start: partial.then_some(from_byte),
                total_bytes: Some(total),
                body: futures::stream::iter(chunks).boxed(),
            })
        }
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        store: Store,
        account: AccountId,
        storage: DownloadStorage,
        server: Arc<FakeServer>,
        covers: Arc<LocalCovers>,
        engine: DownloadEngine,
    }

    impl Fixture {
        async fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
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
            let storage = DownloadStorage::new(dir.path());
            let server = Arc::new(FakeServer::default());
            let covers = Arc::new(LocalCovers::new(storage.clone()));
            let engine = DownloadEngine::new(
                store.clone(),
                storage.clone(),
                Arc::new(FakeSource),
                server.clone(),
                covers.clone(),
            );
            Self {
                _dir: dir,
                store,
                account,
                storage,
                server,
                covers,
                engine,
            }
        }

        /// Adds a song to the library, with `album`/`tag1` as its cover, and queues it.
        async fn queue(&self, track_id: &str) {
            let (a, id) = (self.account, track_id.to_owned());
            self.store
                .call(move |c| {
                    c.execute(
                        "INSERT INTO tracks (account_id, id, name, artist_names, image_item_id, image_tag, is_favorite)
                         VALUES (?1, ?2, ?2, 'A', 'album', 'tag1', 0)",
                        (a, &id),
                    )?;
                    c.execute(
                        "INSERT INTO downloads (account_id, track_id, state) VALUES (?1, ?2, 'queued')",
                        (a, &id),
                    )
                    .map(|_| ())
                })
                .await
                .unwrap();
        }

        fn serve(&self, url: &str, bytes: Vec<u8>) {
            self.server
                .files
                .lock()
                .unwrap()
                .insert(url.to_owned(), bytes);
        }

        async fn row(&self, track_id: &str) -> crate::store::downloads::DownloadRow {
            self.store
                .all_downloads(self.account)
                .await
                .unwrap()
                .into_iter()
                .find(|r| r.track_id == track_id)
                .unwrap()
        }

        async fn run(&self) -> EngineResult {
            self.engine.run(self.account).await.unwrap()
        }

        fn song_file(&self, track_id: &str) -> std::path::PathBuf {
            self.storage
                .song_file(self.account, track_id, DownloadQuality::Original)
        }

        fn write_part(&self, track_id: &str, bytes: &[u8]) {
            let part = DownloadStorage::part_file(&self.song_file(track_id));
            std::fs::create_dir_all(part.parent().unwrap()).unwrap();
            std::fs::write(part, bytes).unwrap();
        }
    }

    #[tokio::test]
    async fn downloads_a_queued_song() {
        let f = Fixture::new().await;
        f.queue("a").await;
        f.serve("song/a", song());

        assert_eq!(f.run().await, EngineResult::Finished);

        let row = f.row("a").await;
        assert_eq!(row.state, DownloadState::Done);
        assert_eq!(row.size_bytes, Some(SONG_LEN as i64));
        assert_eq!(row.quality, Some(DownloadQuality::Original));
        let path = f
            .storage
            .account_dir(f.account)
            .join(row.file_name.unwrap());
        assert_eq!(std::fs::read(path).unwrap(), song());
        assert!(!DownloadStorage::part_file(&f.song_file("a")).exists());
    }

    #[tokio::test]
    async fn resumes_from_what_an_earlier_attempt_left() {
        let f = Fixture::new().await;
        f.queue("a").await;
        f.serve("song/a", song());
        f.write_part("a", &song()[..100_000]);

        f.run().await;

        assert_eq!(*f.server.requested_from.lock().unwrap(), [100_000]);
        assert_eq!(std::fs::read(f.song_file("a")).unwrap(), song());
    }

    #[tokio::test]
    async fn starts_over_when_the_server_cannot_resume() {
        let f = Fixture::new().await;
        f.queue("a").await;
        f.serve("song/a", song());
        *f.server.supports_ranges.lock().unwrap() = false;
        f.write_part("a", &[7; 50_000]);

        f.run().await;

        assert_eq!(f.row("a").await.state, DownloadState::Done);
        assert_eq!(std::fs::read(f.song_file("a")).unwrap(), song());
    }

    #[tokio::test]
    async fn a_lost_connection_keeps_the_part_for_the_next_run() {
        let f = Fixture::new().await;
        f.queue("a").await;
        f.serve("song/a", song());
        *f.server.drop_after_bytes.lock().unwrap() = Some(120_000);

        assert_eq!(f.run().await, EngineResult::RetryLater);

        let failed = f.row("a").await;
        assert_eq!(failed.state, DownloadState::Failed);
        assert_eq!(failed.attempts, 1);
        let part = DownloadStorage::part_file(&f.song_file("a"));
        assert_eq!(std::fs::metadata(&part).unwrap().len(), 120_000);

        *f.server.drop_after_bytes.lock().unwrap() = None;
        assert_eq!(f.run().await, EngineResult::Finished);

        assert_eq!(f.row("a").await.state, DownloadState::Done);
        assert_eq!(std::fs::read(f.song_file("a")).unwrap(), song());
    }

    #[tokio::test]
    async fn a_short_file_is_not_accepted_as_done() {
        let f = Fixture::new().await;
        f.queue("a").await;
        f.serve("song/a", song());
        *f.server.announce_bytes.lock().unwrap() = Some(SONG_LEN as u64 + 10);

        f.run().await;

        assert_eq!(f.row("a").await.state, DownloadState::Failed);
        assert!(!f.song_file("a").exists());
    }

    #[tokio::test]
    async fn attempts_that_get_nowhere_count_up_and_stop_at_the_limit() {
        let f = Fixture::new().await;
        f.queue("a").await;
        *f.server.fail.lock().unwrap() = true;

        for _ in 0..MAX_ATTEMPTS - 1 {
            assert_eq!(f.run().await, EngineResult::RetryLater);
        }
        assert_eq!(f.run().await, EngineResult::Finished);

        let row = f.row("a").await;
        assert_eq!(row.attempts, MAX_ATTEMPTS);
        assert_eq!(row.state, DownloadState::Failed);
    }

    #[tokio::test]
    async fn a_song_gone_from_the_server_is_not_retried() {
        let f = Fixture::new().await;
        f.queue("a").await;

        assert_eq!(f.run().await, EngineResult::Finished);

        let row = f.row("a").await;
        assert_eq!(row.state, DownloadState::Failed);
        assert_eq!(row.attempts, MAX_ATTEMPTS);
    }

    #[tokio::test]
    async fn a_song_removed_while_downloading_leaves_no_file() {
        let f = Fixture::new().await;
        f.queue("a").await;
        f.serve("song/a", song());
        let (store, account) = (f.store.clone(), f.account);
        *f.server.on_request.lock().unwrap() = Some(Box::new(move || {
            Box::pin(async move {
                store
                    .call(move |c| {
                        c.execute(
                            "DELETE FROM downloads WHERE account_id = ?1 AND track_id = 'a'",
                            [account],
                        )
                        .map(|_| ())
                    })
                    .await
                    .unwrap();
            })
        }));

        f.run().await;

        assert!(f.storage.song_files(f.account).is_empty());
    }

    #[tokio::test]
    async fn downloads_every_queued_song_and_their_covers() {
        let f = Fixture::new().await;
        let ids: Vec<String> = (1..=7).map(|i| format!("s{i}")).collect();
        for id in &ids {
            f.queue(id).await;
            f.serve(&format!("song/{id}"), id.as_bytes().to_vec());
        }
        f.serve("cover/album", vec![1, 2, 3]);

        f.run().await;

        for id in &ids {
            assert_eq!(f.row(id).await.state, DownloadState::Done, "{id}");
        }
        let cover = f.storage.cover_file(f.account, "album", "tag1");
        assert_eq!(std::fs::read(&cover).unwrap(), [1, 2, 3]);
        f.covers.load(f.account);
        assert_eq!(f.covers.file("album", "tag1"), Some(cover));
        assert_eq!(f.covers.file("album", "other"), None);
    }
}
