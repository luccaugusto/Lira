use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use walkdir::WalkDir;

use super::covers::Covers;
use super::ids::{album_id, artist_id, track_id};
use super::{ScanProgress, TagInfo, TagReader};
use crate::model::{Album, AlbumCredit, Artist, Track};
use crate::store::local::{LocalFileRow, LocalFolderBatch};

const AUDIO_EXTENSIONS: [&str; 13] = [
    "mp3", "flac", "ogg", "oga", "opus", "m4a", "aac", "wav", "aif", "aiff", "wv", "ape", "mpc",
];
const UNKNOWN_ARTIST: &str = "Unknown artist";

fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.iter().any(|a| a.eq_ignore_ascii_case(e)))
}

/// A folder's rows, ready to write, and its final counts.
pub(super) struct FolderScan {
    pub batch: LocalFolderBatch,
    pub progress: ScanProgress,
}

/// A file read in this scan.
struct ReadFile {
    path: PathBuf,
    mtime: i64,
    info: TagInfo,
}

/// Walks `root` and reads the tags of every new or changed audio file. Blocks.
pub(super) fn scan_folder(
    folder: i64,
    root: &Path,
    known: Vec<LocalFileRow>,
    reader: &dyn TagReader,
    covers: &mut Covers,
    report: &dyn Fn(ScanProgress),
) -> FolderScan {
    let known: HashMap<PathBuf, LocalFileRow> =
        known.into_iter().map(|f| (f.path.clone(), f)).collect();
    let mut progress = ScanProgress {
        folder,
        seen: 0,
        changed: 0,
        unreadable: 0,
        done: false,
    };
    let mut present = HashSet::new();
    // Files under a directory that couldn't be listed are kept, not taken as deleted.
    let mut unlisted = Vec::new();
    let mut files = Vec::new();
    let mut read = Vec::new();
    let walk = WalkDir::new(root)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !(e.file_type().is_dir() && e.is_hidden()));
    for entry in walk {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                tracing::warn!(%error, "couldn't list part of a local folder");
                unlisted.extend(error.path().map(Path::to_path_buf));
                continue;
            }
        };
        if entry.file_type().is_dir() || !is_audio(entry.path()) {
            continue;
        }
        // Follows a symlink to a file; a symlink to a directory is not a file and is skipped.
        let meta = match fs::metadata(entry.path()) {
            Ok(meta) if meta.is_file() => meta,
            _ => continue,
        };
        let size_bytes = meta.len() as i64;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);
        let path = entry.into_path();
        present.insert(path.clone());
        progress.seen += 1;
        let unchanged = known
            .get(&path)
            .is_some_and(|f| f.size_bytes == size_bytes && f.mtime == mtime);
        if !unchanged {
            progress.changed += 1;
            let info = reader.read(&path).unwrap_or_else(|error| {
                tracing::warn!(%error, ?path, "couldn't read a file's tags");
                progress.unreadable += 1;
                TagInfo::default()
            });
            files.push(LocalFileRow {
                track_id: track_id(&path),
                path: path.clone(),
                size_bytes,
                mtime,
            });
            read.push(ReadFile { path, mtime, info });
        }
        report(progress.clone());
    }
    let deleted_track_ids = known
        .into_values()
        .filter(|f| !present.contains(&f.path) && !unlisted.iter().any(|d| f.path.starts_with(d)))
        .map(|f| f.track_id)
        .collect();
    let (artists, albums, tracks) = rows(read, covers);
    FolderScan {
        batch: LocalFolderBatch {
            folder,
            files,
            artists,
            albums,
            tracks,
            deleted_track_ids,
        },
        progress,
    }
}

type Rows = (Vec<Artist>, Vec<(Album, Vec<AlbumCredit>)>, Vec<Track>);

/// Library rows for the files read. Albums are keyed by album artist and name; artists come from album
/// artists only.
fn rows(read: Vec<ReadFile>, covers: &mut Covers) -> Rows {
    let mut artists = BTreeMap::new();
    let mut albums: BTreeMap<String, (Album, Vec<AlbumCredit>)> = BTreeMap::new();
    let mut tracks = Vec::with_capacity(read.len());
    for ReadFile { path, mtime, info } in read {
        let id = track_id(&path);
        let cover = covers.cover(&path, info.picture);
        let album = info.album.map(|name| {
            let album_artist = info
                .album_artist
                .or_else(|| info.artists.first().cloned())
                .unwrap_or_else(|| UNKNOWN_ARTIST.into());
            (album_id(&album_artist, &name), name, album_artist)
        });
        if let Some((album_id, name, album_artist)) = &album {
            let artist_id = artist_id(album_artist);
            artists.entry(artist_id.clone()).or_insert_with(|| Artist {
                id: artist_id.clone(),
                name: album_artist.clone(),
                sort_name: album_artist.clone(),
                image_tag: None,
                is_favorite: false,
            });
            let (entry, _) = albums.entry(album_id.clone()).or_insert_with(|| {
                let album = Album {
                    id: album_id.clone(),
                    name: name.clone(),
                    sort_name: name.clone(),
                    artist_name: album_artist.clone(),
                    year: None,
                    image_tag: None,
                    is_favorite: false,
                    date_created: Some(mtime),
                };
                let credit = AlbumCredit {
                    album_id: album_id.clone(),
                    artist_id,
                    position: 0,
                };
                (album, vec![credit])
            });
            entry.year = entry.year.or(info.year);
            if entry.image_tag.is_none() {
                entry.image_tag = cover.clone();
            }
            entry.date_created = entry.date_created.min(Some(mtime));
        }
        let name = info.title.unwrap_or_else(|| {
            path.file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
        let artist_names = if info.artists.is_empty() {
            UNKNOWN_ARTIST.into()
        } else {
            info.artists.join(", ")
        };
        let album_id = album.as_ref().map(|(id, _, _)| id.clone());
        tracks.push(Track {
            image_item_id: Some(album_id.clone().unwrap_or_else(|| id.clone())),
            id,
            name,
            album_id,
            album_name: album.map(|(_, name, _)| name),
            artist_names,
            disc_number: info.disc,
            track_number: info.track,
            duration_ms: info.duration_ms,
            image_tag: cover,
            is_favorite: false,
            date_created: Some(mtime),
        });
    }
    (
        artists.into_values().collect(),
        albums.into_values().collect(),
        tracks,
    )
}
