//! Music files from folders on disk, kept in the library under the local account.

pub mod covers;
pub mod ids;
pub mod scan;
pub mod tags;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::sync::watch;

use crate::model::{AccountId, Album, AlbumCredit};
use crate::server::LibraryKind;
use crate::store::{Store, StoreError};
use covers::Covers;
pub use tags::LoftyTagReader;

/// What a file's tags say; every field is optional.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TagInfo {
    pub title: Option<String>,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub disc: Option<i32>,
    pub track: Option<i32>,
    pub year: Option<i32>,
    pub duration_ms: Option<i64>,
    /// Image bytes and their extension, "jpg" or "png".
    pub picture: Option<(Vec<u8>, &'static str)>,
}

pub trait TagReader: Send + Sync {
    fn read(&self, path: &Path) -> anyhow::Result<TagInfo>;
}

/// How far the scan of one folder got. `done` marks the folder finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanProgress {
    pub folder: i64,
    pub seen: u32,
    pub changed: u32,
    pub unreadable: u32,
    pub done: bool,
}

/// A root folder; `available` is false when it is missing or not a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFolder {
    pub id: i64,
    pub path: PathBuf,
    pub available: bool,
}

#[derive(thiserror::Error, Debug)]
pub enum LocalError {
    #[error("the folder is inside, or contains, a folder already added")]
    Nested,
    #[error("invalid folder path: {0}")]
    Path(#[from] std::io::Error),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("scan task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

/// The local library: its root folders, their scan, and where each local track's file is.
#[derive(Clone)]
pub struct LocalLibrary {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    reader: Arc<dyn TagReader>,
    covers_dir: PathBuf,
    local: AccountId,
    paths: RwLock<HashMap<String, PathBuf>>,
    scanning: AtomicBool,
    progress: watch::Sender<Option<ScanProgress>>,
}

/// Holds the scanning flag for one scan.
struct Scanning<'a>(&'a AtomicBool);

impl<'a> Scanning<'a> {
    fn start(flag: &'a AtomicBool) -> Option<Self> {
        (!flag.swap(true, Ordering::AcqRel)).then_some(Self(flag))
    }
}

impl Drop for Scanning<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl LocalLibrary {
    /// `covers_dir` receives the cover images, named by their `image_tag`.
    pub async fn new(
        store: Store,
        reader: Arc<dyn TagReader>,
        covers_dir: PathBuf,
    ) -> Result<Self, StoreError> {
        let local = store.local_account().await?;
        let library = Self {
            inner: Arc::new(Inner {
                store,
                reader,
                covers_dir,
                local,
                paths: RwLock::default(),
                scanning: AtomicBool::new(false),
                progress: watch::channel(None).0,
            }),
        };
        library.reindex().await?;
        Ok(library)
    }

    pub async fn folders(&self) -> Result<Vec<LocalFolder>, StoreError> {
        let folders = self.inner.store.local_folders().await?;
        Ok(folders
            .into_iter()
            .map(|(id, path)| LocalFolder {
                id,
                available: path.is_dir(),
                path,
            })
            .collect())
    }

    /// Adds a root without scanning it. Err(LocalError::Nested) when `path` is inside or contains an
    /// existing root.
    pub async fn add_folder(&self, path: PathBuf) -> Result<LocalFolder, LocalError> {
        let path = std::path::absolute(&path)?;
        let roots = self.inner.store.local_folders().await?;
        if roots
            .iter()
            .any(|(_, root)| path.starts_with(root) || root.starts_with(&path))
        {
            return Err(LocalError::Nested);
        }
        let id = self
            .inner
            .store
            .insert_local_folder(&path, now_ms())
            .await?;
        self.reindex().await?;
        Ok(LocalFolder {
            id,
            available: path.is_dir(),
            path,
        })
    }

    /// Removes the root and its tracks; playlist items that point at them stay.
    pub async fn remove_folder(&self, id: i64) -> Result<(), LocalError> {
        let inner = &self.inner;
        inner.store.delete_local_folder(inner.local, id).await?;
        self.reindex().await?;
        Ok(())
    }

    /// Scans every folder, one at a time, reading only new or changed files. Returns at once, without
    /// starting a second scan, while one is running.
    pub async fn scan(&self) -> Result<(), LocalError> {
        let Some(_scanning) = Scanning::start(&self.inner.scanning) else {
            return Ok(());
        };
        let scanned = self.scan_folders().await;
        self.reindex().await?;
        scanned
    }

    pub fn progress(&self) -> watch::Receiver<Option<ScanProgress>> {
        self.inner.progress.subscribe()
    }

    /// The file of a local track, as of the last scan or folder change.
    pub fn path(&self, track_id: &str) -> Option<PathBuf> {
        let paths = self.inner.paths.read().unwrap_or_else(|e| e.into_inner());
        paths.get(track_id).cloned()
    }

    /// The folder's directories that hold tracks, relative to it, each with the tracks directly in it, by
    /// path.
    pub async fn tree(&self, folder: i64) -> Result<Vec<(PathBuf, Vec<String>)>, StoreError> {
        let store = &self.inner.store;
        let Some((_, root)) = store
            .local_folders()
            .await?
            .into_iter()
            .find(|(id, _)| *id == folder)
        else {
            return Ok(Vec::new());
        };
        let mut dirs: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
        for file in store.local_files_in(folder).await? {
            let dir = file
                .path
                .parent()
                .and_then(|p| p.strip_prefix(&root).ok())
                .map(Path::to_path_buf)
                .unwrap_or_default();
            dirs.entry(dir).or_default().push(file.track_id);
        }
        Ok(dirs.into_iter().collect())
    }

    async fn scan_folders(&self) -> Result<(), LocalError> {
        for (folder, root) in self.inner.store.local_folders().await? {
            self.scan_folder(folder, root).await?;
        }
        Ok(())
    }

    async fn scan_folder(&self, folder: i64, root: PathBuf) -> Result<(), LocalError> {
        let known = self.inner.store.local_files_in(folder).await?;
        let inner = self.inner.clone();
        let scanned = tokio::task::spawn_blocking(move || {
            // A missing root may be an unmounted drive: its rows stay until it is back or removed.
            if !root.is_dir() {
                return None;
            }
            let mut covers = Covers::new(inner.covers_dir.clone());
            let report = |p| {
                inner.progress.send_replace(Some(p));
            };
            Some(scan::scan_folder(
                folder,
                &root,
                known,
                inner.reader.as_ref(),
                &mut covers,
                &report,
            ))
        })
        .await?;
        let progress = match scanned {
            Some(mut scanned) => {
                self.keep_stored_album_fields(&mut scanned.batch.albums)
                    .await?;
                let inner = &self.inner;
                inner
                    .store
                    .write_local_folder(inner.local, scanned.batch)
                    .await?;
                scanned.progress
            }
            None => ScanProgress {
                folder,
                seen: 0,
                changed: 0,
                unreadable: 0,
                done: false,
            },
        };
        self.inner.progress.send_replace(Some(ScanProgress {
            done: true,
            ..progress
        }));
        Ok(())
    }

    /// A batch holds only the changed files of an album, so an album already stored keeps its cover when
    /// none of them has one, and its earliest date.
    async fn keep_stored_album_fields(
        &self,
        albums: &mut [(Album, Vec<AlbumCredit>)],
    ) -> Result<(), StoreError> {
        let (store, local) = (&self.inner.store, self.inner.local);
        let stored: HashSet<String> = store
            .library_ids(local, LibraryKind::Albums)
            .await?
            .into_iter()
            .collect();
        for (album, _) in albums.iter_mut().filter(|(a, _)| stored.contains(&a.id)) {
            let Some(old) = store.album_detail(local, &album.id).await? else {
                continue;
            };
            if album.image_tag.is_none() {
                album.image_tag = old.album.image_tag;
            }
            album.year = album.year.or(old.album.year);
            album.date_created = match (album.date_created, old.album.date_created) {
                (Some(new), Some(old)) => Some(new.min(old)),
                (new, old) => new.or(old),
            };
        }
        Ok(())
    }

    async fn reindex(&self) -> Result<(), StoreError> {
        let paths = self.inner.store.all_local_paths().await?;
        *self.inner.paths.write().unwrap_or_else(|e| e.into_inner()) = paths.into_iter().collect();
        Ok(())
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests;
