//! Cover art for library items: kept in memory, cached on disk and fetched from the server a
//! few at a time.

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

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
}

impl CoverKey {
    pub fn new(item_id: impl Into<String>, tag: impl Into<String>, size: u32) -> Self {
        Self {
            item_id: item_id.into(),
            tag: tag.into(),
            size,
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
    source: Arc<dyn CoverSource>,
    local: Option<Arc<dyn LocalCovers>>,
    memory: Mutex<LruCache<CoverKey, Handle>>,
    fetches: Semaphore,
}

impl CoverCache {
    /// A cache that keeps its files in `dir` and fetches missing covers from `source`.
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
        Self {
            inner: Arc::new(Inner {
                dir: dir.into(),
                source,
                local,
                memory: Mutex::new(LruCache::new(memory)),
                fetches: Semaphore::new(fetches.max(1)),
            }),
        }
    }

    /// `~/.cache/lira/covers`.
    #[expect(dead_code, reason = "the app's cover cache is built with it")]
    pub fn default_dir() -> Option<PathBuf> {
        directories::ProjectDirs::from("dev", "lira", "lira")
            .map(|dirs| dirs.cache_dir().join("covers"))
    }

    pub fn path(&self, key: &CoverKey) -> PathBuf {
        self.inner.dir.join(key.file_name())
    }

    /// The cover if it is in memory; never touches the disk or the network.
    pub fn cached(&self, key: &CoverKey) -> Option<Handle> {
        self.memory().get(key).cloned()
    }

    /// The cover from memory, a downloaded file, the disk cache or the server, in that order;
    /// `None` when none of them has it.
    pub async fn load(&self, key: CoverKey) -> Option<Handle> {
        if let Some(handle) = self.cached(&key) {
            return Some(handle);
        }
        let bytes = match self.read_local(&key).await {
            Some(bytes) => bytes,
            None => self.fetch(&key).await?,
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
