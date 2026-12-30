use std::path::{Path, PathBuf};

use rusqlite::{Row, Transaction};

use super::library_write::{KeepFavorite, upsert_albums_tx, upsert_artists_tx, upsert_tracks_tx};
use super::{Store, StoreError, Topic};
use crate::model::{AccountId, Album, AlbumCredit, Artist, Track};

/// The file a local track was read from, with what tells whether it changed since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFileRow {
    pub track_id: String,
    pub path: PathBuf,
    pub size_bytes: i64,
    pub mtime: i64,
}

/// What one scan of a folder found.
#[derive(Debug, Clone, Default)]
pub struct LocalFolderBatch {
    pub folder: i64,
    /// New or changed files only.
    pub files: Vec<LocalFileRow>,
    pub artists: Vec<Artist>,
    pub albums: Vec<(Album, Vec<AlbumCredit>)>,
    pub tracks: Vec<Track>,
    /// Files no longer found.
    pub deleted_track_ids: Vec<String>,
}

/// Paths are stored as text, so one that isn't UTF-8 can't be saved.
fn path_text(path: &Path) -> rusqlite::Result<&str> {
    path.to_str().ok_or_else(|| {
        rusqlite::Error::ToSqlConversionFailure(
            format!("path is not UTF-8: {}", path.display()).into(),
        )
    })
}

fn file_from(r: &Row) -> rusqlite::Result<LocalFileRow> {
    Ok(LocalFileRow {
        track_id: r.get(0)?,
        path: PathBuf::from(r.get::<_, String>(1)?),
        size_bytes: r.get(2)?,
        mtime: r.get(3)?,
    })
}

/// Deletes the local albums no track points at, with their credits, then the artists no album credits.
fn delete_orphans(tx: &Transaction, local: AccountId) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM album_artists WHERE account_id = ?1 AND NOT EXISTS
           (SELECT 1 FROM tracks t WHERE t.account_id = ?1 AND t.album_id = album_artists.album_id)",
        [local],
    )?;
    tx.execute(
        "DELETE FROM albums WHERE account_id = ?1 AND NOT EXISTS
           (SELECT 1 FROM tracks t WHERE t.account_id = ?1 AND t.album_id = albums.id)",
        [local],
    )?;
    tx.execute(
        "DELETE FROM artists WHERE account_id = ?1 AND NOT EXISTS
           (SELECT 1 FROM album_artists c WHERE c.account_id = ?1 AND c.artist_id = artists.id)",
        [local],
    )?;
    Ok(())
}

impl Store {
    /// Saves a folder's scan in one transaction, keeping stored favourites. Deleted tracks lose their file rows;
    /// albums and artists left without tracks go too.
    pub async fn write_local_folder(
        &self,
        local: AccountId,
        batch: LocalFolderBatch,
    ) -> Result<(), StoreError> {
        self.call(move |conn| {
            let tx = conn.transaction()?;
            upsert_artists_tx(&tx, local, &batch.artists, KeepFavorite::Yes)?;
            upsert_albums_tx(&tx, local, &batch.albums, KeepFavorite::Yes)?;
            upsert_tracks_tx(&tx, local, &batch.tracks, KeepFavorite::Yes)?;
            {
                let mut file = tx.prepare(
                    "INSERT INTO local_files (track_id, folder_id, path, size_bytes, mtime)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (track_id) DO UPDATE SET
                       folder_id = excluded.folder_id, path = excluded.path,
                       size_bytes = excluded.size_bytes, mtime = excluded.mtime",
                )?;
                for f in &batch.files {
                    file.execute((
                        &f.track_id,
                        batch.folder,
                        path_text(&f.path)?,
                        f.size_bytes,
                        f.mtime,
                    ))?;
                }
                let mut track =
                    tx.prepare("DELETE FROM tracks WHERE account_id = ?1 AND id = ?2")?;
                let mut file = tx.prepare("DELETE FROM local_files WHERE track_id = ?1")?;
                for id in &batch.deleted_track_ids {
                    track.execute((local, id))?;
                    file.execute([id])?;
                }
            }
            delete_orphans(&tx, local)?;
            tx.commit()
        })
        .await?;
        self.bump(Topic::Library);
        Ok(())
    }

    /// Deletes the folder with its tracks and the albums and artists left without tracks. Playlist items that
    /// point at its tracks stay, so adding the folder again restores them.
    pub async fn delete_local_folder(&self, local: AccountId, id: i64) -> Result<(), StoreError> {
        self.call(move |conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "DELETE FROM tracks WHERE account_id = ?1
                   AND id IN (SELECT track_id FROM local_files WHERE folder_id = ?2)",
                (local, id),
            )?;
            tx.execute("DELETE FROM local_folders WHERE id = ?1", [id])?;
            delete_orphans(&tx, local)?;
            tx.commit()
        })
        .await?;
        self.bump(Topic::Library);
        Ok(())
    }

    /// Fails when the path is already a folder.
    pub async fn insert_local_folder(&self, path: &Path, added_at: i64) -> Result<i64, StoreError> {
        let path = path.to_owned();
        self.call(move |conn| {
            conn.execute(
                "INSERT INTO local_folders (path, added_at) VALUES (?1, ?2)",
                (path_text(&path)?, added_at),
            )?;
            Ok(conn.last_insert_rowid())
        })
        .await
    }

    /// Every folder, by path.
    pub async fn local_folders(&self) -> Result<Vec<(i64, PathBuf)>, StoreError> {
        self.call(|conn| {
            conn.prepare("SELECT id, path FROM local_folders ORDER BY path")?
                .query_map([], |r| {
                    Ok((r.get(0)?, PathBuf::from(r.get::<_, String>(1)?)))
                })?
                .collect()
        })
        .await
    }

    /// The folder's files, by path.
    pub async fn local_files_in(&self, folder: i64) -> Result<Vec<LocalFileRow>, StoreError> {
        self.call(move |conn| {
            conn.prepare(
                "SELECT track_id, path, size_bytes, mtime FROM local_files WHERE folder_id = ?1 ORDER BY path",
            )?
            .query_map([folder], file_from)?
            .collect()
        })
        .await
    }

    /// Every local file as (track id, path), by path.
    pub async fn all_local_paths(&self) -> Result<Vec<(String, PathBuf)>, StoreError> {
        self.call(|conn| {
            conn.prepare("SELECT track_id, path FROM local_files ORDER BY path")?
                .query_map([], |r| {
                    Ok((r.get(0)?, PathBuf::from(r.get::<_, String>(1)?)))
                })?
                .collect()
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::tests::add_account;
    use crate::model::{Album, AlbumCredit, Artist, Track};
    use crate::server::LibraryKind;
    use crate::store::Topic;
    use crate::store::library_write::tests::{is_favorite, playlist_items, track};

    fn artist(id: &str) -> Artist {
        Artist {
            id: id.into(),
            name: id.into(),
            sort_name: id.into(),
            image_tag: None,
            is_favorite: false,
        }
    }

    fn album(id: &str, artists: &[&str]) -> (Album, Vec<AlbumCredit>) {
        let album = Album {
            id: id.into(),
            name: id.into(),
            sort_name: id.into(),
            artist_name: artists[0].into(),
            year: None,
            image_tag: None,
            is_favorite: false,
            date_created: None,
        };
        let credits = artists
            .iter()
            .enumerate()
            .map(|(position, artist)| AlbumCredit {
                album_id: id.into(),
                artist_id: (*artist).into(),
                position: position as i32,
            })
            .collect();
        (album, credits)
    }

    fn song(id: &str, album: &str) -> Track {
        Track {
            album_id: Some(album.into()),
            album_name: Some(album.into()),
            ..track(id)
        }
    }

    fn file(id: &str) -> LocalFileRow {
        LocalFileRow {
            track_id: id.into(),
            path: PathBuf::from(format!("/music/{id}.flac")),
            size_bytes: 10,
            mtime: 1,
        }
    }

    /// Album b1 by r1 holds t1; album b2 by r1 and r2 holds t2.
    fn batch(folder: i64) -> LocalFolderBatch {
        LocalFolderBatch {
            folder,
            files: vec![file("t1"), file("t2")],
            artists: vec![artist("r1"), artist("r2")],
            albums: vec![album("b1", &["r1"]), album("b2", &["r1", "r2"])],
            tracks: vec![song("t1", "b1"), song("t2", "b2")],
            deleted_track_ids: vec![],
        }
    }

    async fn setup() -> (Store, AccountId, i64) {
        let store = Store::open_in_memory().unwrap();
        let local = store.local_account().await.unwrap();
        let folder = store
            .insert_local_folder(Path::new("/music"), 1)
            .await
            .unwrap();
        (store, local, folder)
    }

    async fn ids(store: &Store, local: AccountId, kind: LibraryKind) -> Vec<String> {
        let mut ids = store.library_ids(local, kind).await.unwrap();
        ids.sort();
        ids
    }

    async fn count(store: &Store, sql: &'static str) -> i64 {
        store
            .call(move |c| c.query_row(sql, [], |r| r.get(0)))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn writing_a_folder_inserts_every_row_and_bumps_the_library_once() {
        let (store, local, folder) = setup().await;
        let mut library = store.changes(Topic::Library);

        store
            .write_local_folder(local, batch(folder))
            .await
            .unwrap();

        assert_eq!(ids(&store, local, LibraryKind::Artists).await, ["r1", "r2"]);
        assert_eq!(ids(&store, local, LibraryKind::Albums).await, ["b1", "b2"]);
        assert_eq!(ids(&store, local, LibraryKind::Tracks).await, ["t1", "t2"]);
        assert_eq!(count(&store, "SELECT count(*) FROM album_artists").await, 3);
        assert_eq!(
            store.local_files_in(folder).await.unwrap(),
            [file("t1"), file("t2")]
        );
        assert_eq!(*library.borrow_and_update(), 1);
    }

    #[tokio::test]
    async fn rewriting_a_folder_keeps_local_favourites() {
        let (store, local, folder) = setup().await;
        store
            .write_local_folder(local, batch(folder))
            .await
            .unwrap();
        for (kind, id) in [
            (LibraryKind::Tracks, "t1"),
            (LibraryKind::Albums, "b1"),
            (LibraryKind::Artists, "r1"),
        ] {
            store
                .set_favorite(local, kind, id.into(), true)
                .await
                .unwrap();
        }

        store
            .write_local_folder(local, batch(folder))
            .await
            .unwrap();

        assert!(is_favorite(&store, local, LibraryKind::Tracks, "t1").await);
        assert!(is_favorite(&store, local, LibraryKind::Albums, "b1").await);
        assert!(is_favorite(&store, local, LibraryKind::Artists, "r1").await);
    }

    #[tokio::test]
    async fn deleted_tracks_take_their_files_and_what_they_leave_without_tracks() {
        let (store, local, folder) = setup().await;
        store
            .write_local_folder(local, batch(folder))
            .await
            .unwrap();

        let gone_t1 = LocalFolderBatch {
            folder,
            deleted_track_ids: vec!["t1".into()],
            ..Default::default()
        };
        store.write_local_folder(local, gone_t1).await.unwrap();

        assert_eq!(ids(&store, local, LibraryKind::Tracks).await, ["t2"]);
        assert_eq!(store.local_files_in(folder).await.unwrap(), [file("t2")]);
        assert_eq!(ids(&store, local, LibraryKind::Albums).await, ["b2"]);
        // r1 is still credited on b2.
        assert_eq!(ids(&store, local, LibraryKind::Artists).await, ["r1", "r2"]);

        let gone_t2 = LocalFolderBatch {
            folder,
            deleted_track_ids: vec!["t2".into()],
            ..Default::default()
        };
        store.write_local_folder(local, gone_t2).await.unwrap();

        assert!(ids(&store, local, LibraryKind::Albums).await.is_empty());
        assert!(ids(&store, local, LibraryKind::Artists).await.is_empty());
        assert_eq!(count(&store, "SELECT count(*) FROM album_artists").await, 0);
    }

    #[tokio::test]
    async fn deleting_a_folder_removes_its_library_and_keeps_playlist_items() {
        let (store, local, folder) = setup().await;
        store
            .write_local_folder(local, batch(folder))
            .await
            .unwrap();
        store
            .append_playlist_items(local, "p".into(), vec!["t1".into()])
            .await
            .unwrap();
        let mut library = store.changes(Topic::Library);
        library.mark_unchanged();
        let before = *library.borrow();

        store.delete_local_folder(local, folder).await.unwrap();

        assert!(ids(&store, local, LibraryKind::Tracks).await.is_empty());
        assert!(ids(&store, local, LibraryKind::Albums).await.is_empty());
        assert!(ids(&store, local, LibraryKind::Artists).await.is_empty());
        assert!(store.local_folders().await.unwrap().is_empty());
        assert!(store.all_local_paths().await.unwrap().is_empty());
        assert_eq!(
            playlist_items(&store, local, "p").await,
            [(0, "t1".to_string())]
        );
        assert_eq!(*library.borrow_and_update(), before + 1);
    }

    #[tokio::test]
    async fn folders_and_files_round_trip() {
        let (store, local, folder) = setup().await;
        let other = store
            .insert_local_folder(Path::new("/other"), 2)
            .await
            .unwrap();
        store
            .write_local_folder(local, batch(folder))
            .await
            .unwrap();

        assert_eq!(
            store.local_folders().await.unwrap(),
            [
                (folder, PathBuf::from("/music")),
                (other, PathBuf::from("/other"))
            ]
        );
        assert!(store.local_files_in(other).await.unwrap().is_empty());
        assert_eq!(
            store.all_local_paths().await.unwrap(),
            [
                ("t1".to_string(), PathBuf::from("/music/t1.flac")),
                ("t2".to_string(), PathBuf::from("/music/t2.flac"))
            ]
        );
    }

    #[tokio::test]
    async fn a_folder_path_is_added_once() {
        let (store, _, _) = setup().await;
        assert!(
            store
                .insert_local_folder(Path::new("/music"), 2)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn removing_a_folder_row_removes_its_files() {
        let (store, local, folder) = setup().await;
        store
            .write_local_folder(local, batch(folder))
            .await
            .unwrap();

        store
            .call(move |c| c.execute("DELETE FROM local_folders WHERE id = ?1", [folder]))
            .await
            .unwrap();

        assert_eq!(count(&store, "SELECT count(*) FROM local_files").await, 0);
    }

    #[tokio::test]
    async fn jellyfin_upserts_still_overwrite_favourites() {
        let store = Store::open_in_memory().unwrap();
        let account = add_account(&store, "u").await;
        store
            .upsert_tracks(account, vec![track("t")])
            .await
            .unwrap();
        store
            .set_favorite(account, LibraryKind::Tracks, "t".into(), true)
            .await
            .unwrap();

        store
            .upsert_tracks(account, vec![track("t")])
            .await
            .unwrap();

        assert!(!is_favorite(&store, account, LibraryKind::Tracks, "t").await);
    }
}
