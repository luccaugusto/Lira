//! Cover art for library items: kept in memory, cached on disk and fetched from the server a
//! few at a time.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use iced::widget::image::Handle;
use lru::LruCache;
use tokio::sync::Semaphore;

/// How many covers are kept in memory.
pub const MEMORY_COVERS: usize = 400;
/// How many covers are fetched from the server at once.
pub const PARALLEL_FETCHES: usize = 6;

/// One cover image: an item's image at a tag (which changes when the image does) and a size in
/// pixels.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CoverKey {
    pub item_id: String,
    pub tag: String,
    pub size: u32,
    /// A local file's cover: found in the local covers directory by tag, never fetched.
    pub local: bool,
}

impl CoverKey {
    pub fn new(item_id: impl Into<String>, tag: impl Into<String>, size: u32) -> Self {
        Self {
            item_id: item_id.into(),
            tag: tag.into(),
            size,
            local: false,
        }
    }

    pub fn local(item_id: impl Into<String>, tag: impl Into<String>, size: u32) -> Self {
        Self {
            local: true,
            ..Self::new(item_id, tag, size)
        }
    }

    /// `<item>-<tag>-<size>.jpg`, with anything that isn't a plain letter or digit replaced so
    /// a key can never name a path outside the cache directory.
    pub fn file_name(&self) -> String {
        fn clean(part: &str) -> String {
            part.chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect()
        }
        format!(
            "{}-{}-{}.jpg",
            clean(&self.item_id),
            clean(&self.tag),
            self.size
        )
    }
}

/// Fetches a cover's encoded image bytes from wherever covers come from (the server).
#[async_trait::async_trait]
pub trait CoverSource: Send + Sync {
    async fn fetch(&self, key: &CoverKey) -> anyhow::Result<Vec<u8>>;
}

/// Finds a cover stored with downloaded music, which is used before the cache and the server.
pub trait LocalCovers: Send + Sync {
    fn find(&self, key: &CoverKey) -> Option<PathBuf>;
}

/// Cheap-to-clone handle on the cover cache.
#[derive(Clone)]
pub struct CoverCache {
    inner: Arc<Inner>,
}

struct Inner {
    dir: PathBuf,
    local_dir: PathBuf,
    source: Arc<dyn CoverSource>,
    local: Option<Arc<dyn LocalCovers>>,
    memory: Mutex<LruCache<CoverKey, Handle>>,
    fetches: Semaphore,
    /// Fetches under way, shared by every load of the same cover.
    fetching: Mutex<HashMap<CoverKey, Fetch>>,
}

type Fetch = Shared<BoxFuture<'static, Option<Vec<u8>>>>;

impl CoverCache {
    /// A cache that keeps its files in `dir` and fetches missing covers from `source`. Local
    /// covers are read from `local-covers` beside `dir`. Removes partial files an earlier run
    /// left behind.
    pub fn new(
        dir: impl Into<PathBuf>,
        source: Arc<dyn CoverSource>,
        local: Option<Arc<dyn LocalCovers>>,
    ) -> Self {
        Self::with_limits(dir, source, local, MEMORY_COVERS, PARALLEL_FETCHES)
    }

    fn with_limits(
        dir: impl Into<PathBuf>,
        source: Arc<dyn CoverSource>,
        local: Option<Arc<dyn LocalCovers>>,
        memory: usize,
        fetches: usize,
    ) -> Self {
        let memory = NonZeroUsize::new(memory).unwrap_or(NonZeroUsize::MIN);
        let dir = dir.into();
        remove_partial_files(&dir);
        Self {
            inner: Arc::new(Inner {
                local_dir: dir.with_file_name("local-covers"),
                dir,
                source,
                local,
                memory: Mutex::new(LruCache::new(memory)),
                fetches: Semaphore::new(fetches.max(1)),
                fetching: Mutex::default(),
            }),
        }
    }

    /// `~/.cache/lira/covers`.
    pub fn default_dir() -> Option<PathBuf> {
        directories::ProjectDirs::from("dev", "lira", "lira")
            .map(|dirs| dirs.cache_dir().join("covers"))
    }

    pub fn path(&self, key: &CoverKey) -> PathBuf {
        self.inner.dir.join(key.file_name())
    }

    /// Where the local library keeps its cover images, named `<tag>.<ext>`.
    pub fn local_dir(&self) -> &Path {
        &self.inner.local_dir
    }

    /// The local cover image with `tag`, if there is one.
    pub fn local_file(&self, tag: &str) -> Option<PathBuf> {
        if tag.is_empty() || !tag.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        ["jpg", "png"]
            .into_iter()
            .map(|ext| self.inner.local_dir.join(format!("{tag}.{ext}")))
            .find(|path| path.is_file())
    }

    /// The cover if it is in memory; never touches the disk or the network.
    pub fn cached(&self, key: &CoverKey) -> Option<Handle> {
        self.memory().get(key).cloned()
    }

    /// The cover from memory, a downloaded file, the disk cache or the server, in that order;
    /// `None` when none of them has it. A local cover comes from memory or its file only. Dropping the returned future does not stop a fetch
    /// from the server: the cover is still cached on disk for the next load.
    pub async fn load(&self, key: CoverKey) -> Option<Handle> {
        if let Some(handle) = self.cached(&key) {
            return Some(handle);
        }
        let bytes = if key.local {
            tokio::fs::read(self.local_file(&key.tag)?).await.ok()?
        } else {
            match self.read_local(&key).await {
                Some(bytes) => bytes,
                None => self.shared_fetch(&key).await?,
            }
        };
        let handle = Handle::from_bytes(bytes);
        self.memory().put(key, handle.clone());
        Some(handle)
    }

    async fn read_local(&self, key: &CoverKey) -> Option<Vec<u8>> {
        if let Some(path) = self.inner.local.as_ref().and_then(|local| local.find(key))
            && let Ok(bytes) = tokio::fs::read(path).await
        {
            return Some(bytes);
        }
        tokio::fs::read(self.path(key)).await.ok()
    }

    /// Joins the fetch of `key` under way, or starts one that runs to the end on its own.
    fn shared_fetch(&self, key: &CoverKey) -> Fetch {
        let mut fetching = self.fetching();
        if let Some(fetch) = fetching.get(key) {
            return fetch.clone();
        }
        let (cache, owned) = (self.clone(), key.clone());
        let task = tokio::spawn(async move {
            let bytes = cache.fetch(&owned).await;
            cache.fetching().remove(&owned);
            bytes
        });
        let fetch = async move { task.await.ok().flatten() }.boxed().shared();
        fetching.insert(key.clone(), fetch.clone());
        fetch
    }

    async fn fetch(&self, key: &CoverKey) -> Option<Vec<u8>> {
        let _permit = self.inner.fetches.acquire().await.ok()?;
        let bytes = match self.inner.source.fetch(key).await {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::debug!("couldn't fetch cover {key:?}: {error:#}");
                return None;
            }
        };
        if let Err(error) = write_atomically(&self.path(key), &bytes).await {
            tracing::warn!("couldn't cache cover {key:?}: {error}");
        }
        Some(bytes)
    }

    fn memory(&self) -> std::sync::MutexGuard<'_, LruCache<CoverKey, Handle>> {
        self.inner
            .memory
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn fetching(&self) -> std::sync::MutexGuard<'_, HashMap<CoverKey, Fetch>> {
        self.inner
            .fetching
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn remove_partial_files(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "part")
            && let Err(error) = std::fs::remove_file(&path)
        {
            tracing::warn!("couldn't remove {}: {error}", path.display());
        }
    }
}

/// Writes through a temporary file so a reader never sees half a cover.
async fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    // Unique per write, so two loads of the same cover never share a partial file.
    let partial = path.with_extension(format!(
        "{}-{}.part",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    tokio::fs::write(&partial, bytes).await?;
    tokio::fs::rename(&partial, path).await
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;

    #[derive(Default)]
    struct FakeSource {
        calls: AtomicUsize,
        running: AtomicUsize,
        most_running: AtomicUsize,
        fail: bool,
    }

    #[async_trait::async_trait]
    impl CoverSource for FakeSource {
        async fn fetch(&self, key: &CoverKey) -> anyhow::Result<Vec<u8>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
            self.most_running.fetch_max(running, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(20)).await;
            self.running.fetch_sub(1, Ordering::SeqCst);
            if self.fail {
                anyhow::bail!("offline");
            }
            Ok(format!("cover of {}", key.item_id).into_bytes())
        }
    }

    struct FakeLocal(PathBuf);

    impl LocalCovers for FakeLocal {
        fn find(&self, key: &CoverKey) -> Option<PathBuf> {
            (key.item_id == "downloaded").then(|| self.0.clone())
        }
    }

    fn key(item: &str) -> CoverKey {
        CoverKey::new(item, "tag1", 96)
    }

    #[test]
    fn file_name_is_item_tag_and_size_with_unsafe_characters_replaced() {
        assert_eq!(
            CoverKey::new("a1b2", "c3", 96).file_name(),
            "a1b2-c3-96.jpg"
        );
        assert_eq!(
            CoverKey::new("../etc", "x/y", 48).file_name(),
            "___etc-x_y-48.jpg"
        );
    }

    #[test]
    fn cover_files_live_in_the_cache_directory() {
        let cache = CoverCache::new("/cache/covers", Arc::new(FakeSource::default()), None);
        assert_eq!(
            cache.path(&key("abc")),
            PathBuf::from("/cache/covers/abc-tag1-96.jpg")
        );
    }

    #[tokio::test]
    async fn a_fetched_cover_is_kept_in_memory_and_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let source = Arc::new(FakeSource::default());
        let cache = CoverCache::new(dir.path(), source.clone(), None);

        assert!(cache.cached(&key("a")).is_none());
        assert!(cache.load(key("a")).await.is_some());
        assert!(cache.cached(&key("a")).is_some());
        assert_eq!(std::fs::read(cache.path(&key("a"))).unwrap(), b"cover of a");

        cache.load(key("a")).await;
        assert_eq!(source.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn memory_keeps_only_the_most_recently_used_covers() {
        let dir = tempfile::tempdir().unwrap();
        let source = Arc::new(FakeSource::default());
        let cache = CoverCache::with_limits(dir.path(), source.clone(), None, 2, 6);

        cache.load(key("a")).await;
        cache.load(key("b")).await;
        cache.cached(&key("a"));
        cache.load(key("c")).await;

        assert!(cache.cached(&key("a")).is_some());
        assert!(cache.cached(&key("b")).is_none());
        assert!(cache.cached(&key("c")).is_some());

        // An evicted cover comes back from the disk, not the server.
        assert!(cache.load(key("b")).await.is_some());
        assert_eq!(source.calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn downloaded_covers_are_used_before_the_cache_and_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("downloaded.jpg");
        std::fs::write(&file, b"local bytes").unwrap();
        let source = Arc::new(FakeSource::default());
        let cache = CoverCache::new(
            dir.path().join("covers"),
            source.clone(),
            Some(Arc::new(FakeLocal(file))),
        );

        assert!(cache.load(key("downloaded")).await.is_some());
        assert_eq!(source.calls.load(Ordering::SeqCst), 0);
        assert!(!cache.path(&key("downloaded")).exists());
    }

    #[tokio::test]
    async fn a_local_cover_loads_from_its_file_without_a_fetch() {
        let dir = tempfile::tempdir().unwrap();
        let source = Arc::new(FakeSource::default());
        let cache = CoverCache::new(dir.path().join("covers"), source.clone(), None);
        std::fs::create_dir_all(cache.local_dir()).unwrap();
        std::fs::write(cache.local_dir().join("abc123.png"), b"png").unwrap();

        assert!(
            cache
                .load(CoverKey::local("album", "abc123", 96))
                .await
                .is_some()
        );
        assert_eq!(source.calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_local_cover_without_a_file_is_none_and_never_fetched() {
        let dir = tempfile::tempdir().unwrap();
        let source = Arc::new(FakeSource::default());
        let cache = CoverCache::new(dir.path().join("covers"), source.clone(), None);

        assert!(
            cache
                .load(CoverKey::local("album", "missing", 96))
                .await
                .is_none()
        );
        assert!(
            cache
                .load(CoverKey::local("album", "../escape", 96))
                .await
                .is_none()
        );
        assert_eq!(source.calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_failed_fetch_gives_no_cover_and_caches_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let source = Arc::new(FakeSource {
            fail: true,
            ..FakeSource::default()
        });
        let cache = CoverCache::new(dir.path(), source.clone(), None);

        assert!(cache.load(key("a")).await.is_none());
        assert!(cache.cached(&key("a")).is_none());
        assert!(!cache.path(&key("a")).exists());
        cache.load(key("a")).await;
        assert_eq!(source.calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn loads_of_the_same_cover_share_one_fetch() {
        let dir = tempfile::tempdir().unwrap();
        let source = Arc::new(FakeSource::default());
        let cache = CoverCache::new(dir.path(), source.clone(), None);

        let (a, b) = tokio::join!(cache.load(key("a")), cache.load(key("a")));

        assert!(a.is_some() && b.is_some());
        assert_eq!(source.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_cancelled_load_still_caches_the_cover() {
        let dir = tempfile::tempdir().unwrap();
        let source = Arc::new(FakeSource::default());
        let cache = CoverCache::new(dir.path(), source.clone(), None);

        let load = tokio::spawn({
            let cache = cache.clone();
            async move { cache.load(key("a")).await }
        });
        tokio::time::sleep(Duration::from_millis(5)).await;
        load.abort();
        let path = cache.path(&key("a"));
        for _ in 0..200 {
            if path.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        assert_eq!(std::fs::read(&path).unwrap(), b"cover of a");
        cache.load(key("a")).await;
        assert_eq!(source.calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn opening_the_cache_removes_partial_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a-t-96.123-0.part"), b"half").unwrap();
        std::fs::write(dir.path().join("b-t-96.jpg"), b"whole").unwrap();

        CoverCache::new(dir.path(), Arc::new(FakeSource::default()), None);

        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["b-t-96.jpg"]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn at_most_six_covers_are_fetched_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let source = Arc::new(FakeSource::default());
        let cache = CoverCache::new(dir.path(), source.clone(), None);

        let loads = (0..30).map(|i| {
            let cache = cache.clone();
            tokio::spawn(async move { cache.load(key(&format!("item{i}"))).await })
        });
        for load in futures::future::join_all(loads).await {
            assert!(load.unwrap().is_some());
        }

        assert_eq!(source.calls.load(Ordering::SeqCst), 30);
        assert_eq!(source.most_running.load(Ordering::SeqCst), PARALLEL_FETCHES);
    }
}
