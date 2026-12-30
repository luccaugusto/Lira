use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, SystemTime};

use super::*;
use crate::model::{AccountId, Track};
use crate::server::LibraryKind;
use crate::store::Store;

/// Answers by file name; a file it has no answer for reads as untagged.
#[derive(Default)]
struct FakeReader {
    answers: Mutex<HashMap<String, Result<TagInfo, String>>>,
    reads: Mutex<Vec<PathBuf>>,
    /// The first read signals the sender, then waits on the receiver.
    gate: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
}

impl FakeReader {
    fn answer(&self, file: &str, info: TagInfo) {
        self.answers.lock().unwrap().insert(file.into(), Ok(info));
    }

    fn fail(&self, file: &str) {
        self.answers
            .lock()
            .unwrap()
            .insert(file.into(), Err("broken".into()));
    }

    fn take_reads(&self) -> Vec<String> {
        let mut names: Vec<String> = std::mem::take(&mut *self.reads.lock().unwrap())
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl TagReader for FakeReader {
    fn read(&self, path: &Path) -> anyhow::Result<TagInfo> {
        self.reads.lock().unwrap().push(path.to_owned());
        let gate = self.gate.lock().unwrap().take();
        if let Some((started, release)) = gate {
            started.send(()).unwrap();
            release.recv().unwrap();
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        match self.answers.lock().unwrap().get(&name) {
            Some(Ok(info)) => Ok(info.clone()),
            Some(Err(e)) => Err(anyhow::anyhow!("{e}")),
            None => Ok(TagInfo::default()),
        }
    }
}

fn tags(title: &str, artist: &str, album: &str, album_artist: Option<&str>) -> TagInfo {
    TagInfo {
        title: Some(title.into()),
        artists: vec![artist.into()],
        album: Some(album.into()),
        album_artist: album_artist.map(Into::into),
        track: Some(1),
        ..TagInfo::default()
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    covers: PathBuf,
    store: Store,
    local: AccountId,
    reader: Arc<FakeReader>,
    library: LocalLibrary,
    folder: i64,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("music");
        let covers = dir.path().join("covers");
        fs::create_dir(&root).unwrap();
        let store = Store::open_in_memory().unwrap();
        let local = store.local_account().await.unwrap();
        let reader = Arc::new(FakeReader::default());
        let library = LocalLibrary::new(store.clone(), reader.clone(), covers.clone())
            .await
            .unwrap();
        let folder = library.add_folder(root.clone()).await.unwrap().id;
        Self {
            _dir: dir,
            root,
            covers,
            store,
            local,
            reader,
            library,
            folder,
        }
    }

    fn write(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let path = self.root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    fn touch(&self, rel: &str) {
        let file = fs::File::options()
            .write(true)
            .open(self.root.join(rel))
            .unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(60))
            .unwrap();
    }

    async fn scan(&self) {
        self.library.scan().await.unwrap();
    }

    async fn ids(&self, kind: LibraryKind) -> Vec<String> {
        let mut ids = self.store.library_ids(self.local, kind).await.unwrap();
        ids.sort();
        ids
    }

    async fn track(&self, rel: &str) -> Option<Track> {
        let id = ids::track_id(&self.root.join(rel));
        self.store
            .tracks_by_ids(self.local, vec![id])
            .await
            .unwrap()
            .pop()
    }

    fn progress(&self) -> ScanProgress {
        self.library.progress().borrow().clone().unwrap()
    }
}

#[tokio::test]
async fn a_first_scan_inserts_tracks_albums_artists_and_credits() {
    let f = Fixture::new().await;
    f.write("a/1.mp3", b"1");
    f.write("a/2.FLAC", b"2");
    f.write("a/notes.txt", b"x");
    f.write(".hidden/3.mp3", b"3");
    f.reader
        .answer("1.mp3", tags("One", "Singer", "Album", Some("Band")));
    f.reader
        .answer("2.FLAC", tags("Two", "Guest", "Album", Some("Band")));

    f.scan().await;

    let album = ids::album_id("Band", "Album");
    assert_eq!(
        f.ids(LibraryKind::Albums).await,
        std::slice::from_ref(&album)
    );
    assert_eq!(f.ids(LibraryKind::Artists).await, [ids::artist_id("Band")]);
    assert_eq!(f.ids(LibraryKind::Tracks).await.len(), 2);
    let detail = f
        .store
        .album_detail(f.local, &album)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.album.name, "Album");
    assert_eq!(detail.album.artist_name, "Band");
    assert_eq!(detail.artists.len(), 1);
    assert_eq!(detail.tracks.len(), 2);
    let one = f.track("a/1.mp3").await.unwrap();
    assert_eq!(
        (
            one.name.as_str(),
            one.artist_names.as_str(),
            one.album_id.as_deref(),
            one.album_name.as_deref(),
            one.is_favorite,
        ),
        ("One", "Singer", Some(album.as_str()), Some("Album"), false)
    );
    assert_eq!(one.image_item_id.as_deref(), Some(album.as_str()));
    assert_eq!(f.library.path(&one.id), Some(f.root.join("a/1.mp3")));
    assert_eq!(f.reader.take_reads(), ["1.mp3", "2.FLAC"]);
    let progress = f.progress();
    assert_eq!(
        (
            progress.folder,
            progress.seen,
            progress.changed,
            progress.unreadable,
            progress.done
        ),
        (f.folder, 2, 2, 0, true)
    );
}

#[tokio::test]
async fn a_second_scan_with_nothing_changed_reads_no_tags() {
    let f = Fixture::new().await;
    f.write("1.mp3", b"1");
    f.scan().await;
    f.reader.take_reads();

    f.scan().await;

    assert!(f.reader.take_reads().is_empty());
    assert_eq!(f.ids(LibraryKind::Tracks).await.len(), 1);
    assert_eq!((f.progress().seen, f.progress().changed), (1, 0));
}

#[tokio::test]
async fn a_changed_file_is_read_again_and_keeps_its_favourite() {
    let f = Fixture::new().await;
    f.write("1.mp3", b"1");
    f.write("2.mp3", b"2");
    f.reader.answer("1.mp3", tags("Old", "A", "Album", None));
    f.scan().await;
    let id = f.track("1.mp3").await.unwrap().id;
    f.store
        .set_favorite(f.local, LibraryKind::Tracks, id, true)
        .await
        .unwrap();
    f.reader.take_reads();

    f.reader.answer("1.mp3", tags("New", "A", "Album", None));
    f.touch("1.mp3");
    f.scan().await;

    assert_eq!(f.reader.take_reads(), ["1.mp3"]);
    let track = f.track("1.mp3").await.unwrap();
    assert_eq!(track.name, "New");
    assert!(track.is_favorite);
}

#[tokio::test]
async fn a_deleted_file_loses_its_track() {
    let f = Fixture::new().await;
    let gone = f.write("1.mp3", b"1");
    f.write("2.mp3", b"2");
    f.scan().await;

    fs::remove_file(&gone).unwrap();
    f.scan().await;

    assert!(f.track("1.mp3").await.is_none());
    assert!(f.track("2.mp3").await.is_some());
    let files = f.store.local_files_in(f.folder).await.unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(f.library.path(&ids::track_id(&gone)), None);
}

#[tokio::test]
async fn removing_a_folder_deletes_its_tracks_and_paths() {
    let f = Fixture::new().await;
    let file = f.write("1.mp3", b"1");
    f.scan().await;

    f.library.remove_folder(f.folder).await.unwrap();

    assert!(f.ids(LibraryKind::Tracks).await.is_empty());
    assert!(f.library.folders().await.unwrap().is_empty());
    assert_eq!(f.library.path(&ids::track_id(&file)), None);
}

#[tokio::test]
async fn a_missing_root_keeps_its_tracks_and_is_unavailable() {
    let f = Fixture::new().await;
    f.write("1.mp3", b"1");
    f.scan().await;

    fs::remove_dir_all(&f.root).unwrap();
    f.scan().await;

    assert_eq!(f.ids(LibraryKind::Tracks).await.len(), 1);
    let folders = f.library.folders().await.unwrap();
    assert_eq!(
        folders,
        [LocalFolder {
            id: f.folder,
            path: f.root.clone(),
            available: false
        }]
    );
}

#[tokio::test]
async fn a_scan_while_one_runs_returns_at_once() {
    let f = Fixture::new().await;
    f.write("1.mp3", b"1");
    f.write("2.mp3", b"2");
    let (started_tx, started) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    *f.reader.gate.lock().unwrap() = Some((started_tx, release_rx));

    let first = tokio::spawn({
        let library = f.library.clone();
        async move { library.scan().await }
    });
    tokio::task::spawn_blocking(move || started.recv().unwrap())
        .await
        .unwrap();
    f.library.scan().await.unwrap();
    release.send(()).unwrap();
    first.await.unwrap().unwrap();

    assert_eq!(f.reader.take_reads(), ["1.mp3", "2.mp3"]);
}

#[tokio::test]
async fn missing_tags_fall_back() {
    let f = Fixture::new().await;
    f.write("Bare Song.mp3", b"1");
    f.write("no-album-artist.mp3", b"2");
    f.reader
        .answer("no-album-artist.mp3", tags("Song", "Singer", "Album", None));

    f.scan().await;

    let bare = f.track("Bare Song.mp3").await.unwrap();
    assert_eq!(
        (
            bare.name.as_str(),
            bare.artist_names.as_str(),
            bare.album_id.clone()
        ),
        ("Bare Song", "Unknown artist", None)
    );
    assert_eq!(bare.image_item_id.as_deref(), Some(bare.id.as_str()));
    let album = ids::album_id("Singer", "Album");
    assert_eq!(
        f.ids(LibraryKind::Albums).await,
        std::slice::from_ref(&album)
    );
    let detail = f
        .store
        .album_detail(f.local, &album)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.album.artist_name, "Singer");
    assert_eq!(
        f.ids(LibraryKind::Artists).await,
        [ids::artist_id("Singer")]
    );
}

#[tokio::test]
async fn the_same_album_name_under_two_album_artists_is_two_albums() {
    let f = Fixture::new().await;
    f.write("1.mp3", b"1");
    f.write("2.mp3", b"2");
    f.reader
        .answer("1.mp3", tags("One", "A", "Greatest Hits", Some("A")));
    f.reader
        .answer("2.mp3", tags("Two", "B", "Greatest Hits", Some("B")));

    f.scan().await;

    assert_eq!(f.ids(LibraryKind::Albums).await.len(), 2);
    assert_eq!(f.ids(LibraryKind::Artists).await.len(), 2);
}

#[tokio::test]
async fn an_unreadable_file_is_counted_and_still_inserted() {
    let f = Fixture::new().await;
    f.write("broken.mp3", b"1");
    f.reader.fail("broken.mp3");

    f.scan().await;

    assert_eq!(f.track("broken.mp3").await.unwrap().name, "broken");
    assert_eq!(f.progress().unreadable, 1);
}

#[tokio::test]
async fn an_embedded_picture_is_written_once_and_becomes_the_cover() {
    let f = Fixture::new().await;
    f.write("1.mp3", b"1");
    f.write("2.mp3", b"2");
    for file in ["1.mp3", "2.mp3"] {
        f.reader.answer(
            file,
            TagInfo {
                picture: Some((b"jpeg bytes".to_vec(), "jpg")),
                ..tags(file, "A", "Album", None)
            },
        );
    }

    f.scan().await;
    f.touch("1.mp3");
    f.scan().await;

    let hash = ids::content_hash(b"jpeg bytes");
    let written: Vec<_> = fs::read_dir(&f.covers).unwrap().collect();
    assert_eq!(written.len(), 1);
    assert_eq!(
        fs::read(f.covers.join(format!("{hash}.jpg"))).unwrap(),
        b"jpeg bytes"
    );
    assert_eq!(
        f.track("1.mp3").await.unwrap().image_tag.as_deref(),
        Some(hash.as_str())
    );
    let album = f
        .store
        .album_detail(f.local, &ids::album_id("A", "Album"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(album.album.image_tag.as_deref(), Some(hash.as_str()));
}

#[tokio::test]
async fn a_folder_image_is_the_cover_of_files_without_a_picture() {
    let f = Fixture::new().await;
    f.write("with/1.mp3", b"1");
    f.write("with/Cover.JPG", b"folder art");
    f.write("with/back.jpg", b"other art");
    f.write("without/2.mp3", b"2");

    f.scan().await;

    let hash = ids::content_hash(b"folder art");
    assert_eq!(
        f.track("with/1.mp3").await.unwrap().image_tag.as_deref(),
        Some(hash.as_str())
    );
    assert!(f.covers.join(format!("{hash}.jpg")).exists());
    assert_eq!(f.track("without/2.mp3").await.unwrap().image_tag, None);
}

#[tokio::test]
async fn a_rescan_of_one_file_keeps_the_albums_cover() {
    let f = Fixture::new().await;
    f.write("1.mp3", b"1");
    f.write("2.mp3", b"2");
    f.reader.answer(
        "1.mp3",
        TagInfo {
            picture: Some((b"art".to_vec(), "png")),
            ..tags("One", "A", "Album", None)
        },
    );
    f.reader.answer("2.mp3", tags("Two", "A", "Album", None));
    f.scan().await;

    f.touch("2.mp3");
    f.scan().await;

    let album = f
        .store
        .album_detail(f.local, &ids::album_id("A", "Album"))
        .await
        .unwrap()
        .unwrap();
    let hash = ids::content_hash(b"art");
    assert_eq!(album.album.image_tag.as_deref(), Some(hash.as_str()));
}

#[tokio::test]
async fn nested_roots_are_rejected_both_ways() {
    let f = Fixture::new().await;
    let inner = f.root.join("inner");
    fs::create_dir(&inner).unwrap();

    let inside = f.library.add_folder(inner).await;
    let around = f
        .library
        .add_folder(f.root.parent().unwrap().to_owned())
        .await;

    assert!(matches!(inside, Err(LocalError::Nested)));
    assert!(matches!(around, Err(LocalError::Nested)));
    assert_eq!(f.library.folders().await.unwrap().len(), 1);
}

#[tokio::test]
async fn the_tree_lists_each_directory_with_its_own_tracks() {
    let f = Fixture::new().await;
    let top = f.write("top.mp3", b"1");
    let deep = f.write("a/b/deep.mp3", b"2");
    f.scan().await;

    let tree = f.library.tree(f.folder).await.unwrap();

    assert_eq!(
        tree,
        [
            (PathBuf::new(), vec![ids::track_id(&top)]),
            (PathBuf::from("a/b"), vec![ids::track_id(&deep)]),
        ]
    );
}
