use std::collections::{HashMap, HashSet};

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{OptionalExtension, Row, named_params};

use super::{Store, StoreError, Topic};
use crate::downloads::quality::DownloadQuality;
use crate::model::AccountId;

/// What the user can choose to download; its songs are worked out from the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CollectionKind {
    Album,
    Playlist,
    Favourites,
}

impl CollectionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Album => "album",
            Self::Playlist => "playlist",
            Self::Favourites => "favourites",
        }
    }

    /// The id stored for a collection of this kind: Favourites has none.
    fn stored_id(self, id: &str) -> String {
        match self {
            Self::Favourites => String::new(),
            _ => id.to_owned(),
        }
    }
}

impl std::str::FromStr for CollectionKind {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, ()> {
        [Self::Album, Self::Playlist, Self::Favourites]
            .into_iter()
            .find(|k| k.as_str() == value)
            .ok_or(())
    }
}

/// Where a song's download stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DownloadState {
    Queued,
    Downloading,
    Done,
    Failed,
}

impl DownloadState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Downloading => "downloading",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}

impl std::str::FromStr for DownloadState {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, ()> {
        [Self::Queued, Self::Downloading, Self::Done, Self::Failed]
            .into_iter()
            .find(|s| s.as_str() == value)
            .ok_or(())
    }
}

macro_rules! text_enum_sql {
    ($t:ty) => {
        impl FromSql for $t {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                value
                    .as_str()?
                    .parse()
                    .map_err(|_| FromSqlError::InvalidType)
            }
        }

        impl ToSql for $t {
            fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                Ok(self.as_str().into())
            }
        }
    };
}

text_enum_sql!(CollectionKind);
text_enum_sql!(DownloadState);

/// One song that some downloaded collection includes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadRow {
    pub track_id: String,
    pub state: DownloadState,
    /// The file in the account's download folder; set once the song is done.
    pub file_name: Option<String>,
    pub size_bytes: Option<i64>,
    pub quality: Option<DownloadQuality>,
    /// Failed attempts in a row; an attempt that downloads anything starts the count again.
    pub attempts: u32,
    /// Why the last attempt failed, in words for the user.
    pub failure: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedDownload {
    pub track_id: String,
    pub name: String,
    pub attempts: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CollectionProgress {
    pub total: u32,
    pub done: u32,
}

/// `name` and `artist_names` are `None` for a song no longer in the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedDownload {
    pub track_id: String,
    pub name: Option<String>,
    pub artist_names: Option<String>,
    pub failure: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DownloadSummary {
    pub queued: u32,
    pub downloading: u32,
    pub done: u32,
    pub failed: u32,
    pub done_bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadCollection {
    pub kind: CollectionKind,
    /// Empty for Favourites.
    pub id: String,
    /// `None` for Favourites, and for an album or playlist no longer in the library.
    pub name: Option<String>,
    pub image_tag: Option<String>,
}

/// One cover image a download needs.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CoverKey {
    pub item_id: String,
    pub tag: String,
}

/// The songs some downloaded collection includes: an album's songs, a playlist's current songs,
/// or every favourite song. Binds `:account`.
const WANTED: &str = "
    SELECT t.id FROM tracks t
    WHERE t.account_id = :account AND (
        t.album_id IN (
            SELECT c.id FROM download_collections c
            WHERE c.account_id = :account AND c.kind = 'album'
        )
        OR t.id IN (
            SELECT i.track_id FROM playlist_items i
            JOIN download_collections c
                ON c.account_id = i.account_id AND c.kind = 'playlist' AND c.id = i.playlist_id
            WHERE i.account_id = :account
        )
        OR (t.is_favorite = 1 AND EXISTS (
            SELECT 1 FROM download_collections c
            WHERE c.account_id = :account AND c.kind = 'favourites'
        ))
    )";

/// Progress over the account's tracks `t`; callers append AND conditions. Binds `:account`.
const PROGRESS: &str = "
    SELECT COUNT(*), COALESCE(SUM(d.state = 'done'), 0) FROM tracks t
    LEFT JOIN downloads d ON d.account_id = t.account_id AND d.track_id = t.id
    WHERE t.account_id = :account";

const ROW_COLS: &str = "track_id, state, file_name, size_bytes, quality, attempts, failure";

fn row_from(r: &Row) -> rusqlite::Result<DownloadRow> {
    let quality: Option<String> = r.get(4)?;
    Ok(DownloadRow {
        track_id: r.get(0)?,
        state: r.get(1)?,
        file_name: r.get(2)?,
        size_bytes: r.get(3)?,
        quality: quality.and_then(|q| q.parse().ok()),
        attempts: r.get(5)?,
        failure: r.get(6)?,
    })
}

fn progress_from(r: &Row) -> rusqlite::Result<CollectionProgress> {
    Ok(CollectionProgress {
        total: r.get(0)?,
        done: r.get(1)?,
    })
}

fn ids_json(ids: &[String]) -> String {
    serde_json::to_string(ids).expect("string list serialises")
}

impl Store {
    pub async fn add_collection(
        &self,
        account: AccountId,
        kind: CollectionKind,
        id: &str,
        added_at_ms: i64,
    ) -> Result<(), StoreError> {
        let id = kind.stored_id(id);
        self.call(move |c| {
            c.execute(
                "INSERT INTO download_collections (account_id, kind, id, added_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (account_id, kind, id) DO UPDATE SET added_at = excluded.added_at",
                (account, kind, &id, added_at_ms),
            )
            .map(|_| ())
        })
        .await?;
        self.bump(Topic::Downloads);
        Ok(())
    }

    pub async fn remove_collection(
        &self,
        account: AccountId,
        kind: CollectionKind,
        id: &str,
    ) -> Result<(), StoreError> {
        let id = kind.stored_id(id);
        self.call(move |c| {
            c.execute(
                "DELETE FROM download_collections WHERE account_id = ?1 AND kind = ?2 AND id = ?3",
                (account, kind, &id),
            )
            .map(|_| ())
        })
        .await?;
        self.bump(Topic::Downloads);
        Ok(())
    }

    /// Forgets every downloaded collection and song of the account.
    pub async fn remove_all_downloads(&self, account: AccountId) -> Result<(), StoreError> {
        self.call(move |c| {
            let tx = c.transaction()?;
            tx.execute(
                "DELETE FROM download_collections WHERE account_id = ?1",
                [account],
            )?;
            tx.execute("DELETE FROM downloads WHERE account_id = ?1", [account])?;
            tx.commit()
        })
        .await?;
        self.bump(Topic::Downloads);
        Ok(())
    }

    pub async fn is_collection_downloaded(
        &self,
        account: AccountId,
        kind: CollectionKind,
        id: &str,
    ) -> Result<bool, StoreError> {
        let id = kind.stored_id(id);
        self.call(move |c| {
            c.query_row(
                "SELECT EXISTS (SELECT 1 FROM download_collections WHERE account_id = ?1 AND kind = ?2 AND id = ?3)",
                (account, kind, &id),
                |r| r.get(0),
            )
        })
        .await
    }

    /// How many of the collection's songs there are and how many are downloaded, whether or
    /// not the collection itself is downloaded.
    pub async fn collection_progress(
        &self,
        account: AccountId,
        kind: CollectionKind,
        id: &str,
    ) -> Result<CollectionProgress, StoreError> {
        let id = id.to_owned();
        self.call(move |c| {
            let progress = progress_from;
            match kind {
                CollectionKind::Album => c.query_row(
                    &format!("{PROGRESS} AND t.album_id = :id"),
                    named_params! {":account": account, ":id": id},
                    progress,
                ),
                CollectionKind::Playlist => c.query_row(
                    &format!(
                        "{PROGRESS} AND t.id IN (
                            SELECT track_id FROM playlist_items WHERE account_id = :account AND playlist_id = :id
                        )"
                    ),
                    named_params! {":account": account, ":id": id},
                    progress,
                ),
                CollectionKind::Favourites => c.query_row(
                    &format!("{PROGRESS} AND t.is_favorite = 1"),
                    named_params! {":account": account},
                    progress,
                ),
            }
        })
        .await
    }

    /// Downloaded collections, Favourites first, then by name.
    pub async fn collections(
        &self,
        account: AccountId,
    ) -> Result<Vec<DownloadCollection>, StoreError> {
        self.call(move |c| {
            c.prepare(
                "SELECT c.kind, c.id, COALESCE(a.name, p.name), COALESCE(a.image_tag, p.image_tag)
                 FROM download_collections c
                 LEFT JOIN albums a ON c.kind = 'album' AND a.account_id = c.account_id AND a.id = c.id
                 LEFT JOIN playlists p ON c.kind = 'playlist' AND p.account_id = c.account_id AND p.id = c.id
                 WHERE c.account_id = ?1
                 ORDER BY c.kind = 'favourites' DESC, COALESCE(a.sort_name, p.sort_name) COLLATE NOCASE, c.id",
            )?
            .query_map([account], |r| {
                Ok(DownloadCollection {
                    kind: r.get(0)?,
                    id: r.get(1)?,
                    name: r.get(2)?,
                    image_tag: r.get(3)?,
                })
            })?
            .collect()
        })
        .await
    }

    /// Queues every song a downloaded collection includes that has no download yet, and deletes
    /// the downloads no downloaded collection includes anymore. Returns the deleted track ids,
    /// whose files are the caller's to delete.
    pub async fn reconcile_downloads(&self, account: AccountId) -> Result<Vec<String>, StoreError> {
        let removed = self
            .call(move |c| {
                let tx = c.transaction()?;
                tx.execute(
                    &format!(
                        "INSERT OR IGNORE INTO downloads (account_id, track_id, state, attempts)
                         SELECT :account, w.id, 'queued', 0 FROM ({WANTED}) w"
                    ),
                    named_params! {":account": account},
                )?;
                let unwanted: Vec<String> = tx
                    .prepare(&format!(
                        "SELECT track_id FROM downloads WHERE account_id = :account AND track_id NOT IN ({WANTED})"
                    ))?
                    .query_map(named_params! {":account": account}, |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                tx.execute(
                    "DELETE FROM downloads WHERE account_id = ?1 AND track_id IN (SELECT value FROM json_each(?2))",
                    (account, ids_json(&unwanted)),
                )?;
                tx.commit()?;
                Ok(unwanted)
            })
            .await?;
        self.bump(Topic::Downloads);
        Ok(removed)
    }

    pub async fn all_downloads(&self, account: AccountId) -> Result<Vec<DownloadRow>, StoreError> {
        self.call(move |c| {
            c.prepare(&format!(
                "SELECT {ROW_COLS} FROM downloads WHERE account_id = ?1"
            ))?
            .query_map([account], row_from)?
            .collect()
        })
        .await
    }

    /// The download state of each of the account's songs that has one.
    pub async fn download_states(
        &self,
        account: AccountId,
    ) -> Result<HashMap<String, DownloadState>, StoreError> {
        self.call(move |c| {
            c.prepare("SELECT track_id, state FROM downloads WHERE account_id = ?1")?
                .query_map([account], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })
        .await
    }

    /// The file name of every downloaded song, by track id.
    pub async fn done_files(
        &self,
        account: AccountId,
    ) -> Result<HashMap<String, String>, StoreError> {
        self.call(move |c| {
            c.prepare(
                "SELECT track_id, file_name FROM downloads
                 WHERE account_id = ?1 AND state = 'done' AND file_name IS NOT NULL",
            )?
            .query_map([account], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
        })
        .await
    }

    pub async fn download_summary(
        &self,
        account: AccountId,
    ) -> Result<DownloadSummary, StoreError> {
        self.call(move |c| {
            c.query_row(
                "SELECT
                    COALESCE(SUM(state = 'queued'), 0),
                    COALESCE(SUM(state = 'downloading'), 0),
                    COALESCE(SUM(state = 'done'), 0),
                    COALESCE(SUM(state = 'failed'), 0),
                    COALESCE(SUM(CASE WHEN state = 'done' THEN size_bytes END), 0)
                 FROM downloads WHERE account_id = ?1",
                [account],
                |r| {
                    Ok(DownloadSummary {
                        queued: r.get(0)?,
                        downloading: r.get(1)?,
                        done: r.get(2)?,
                        failed: r.get(3)?,
                        done_bytes: r.get(4)?,
                    })
                },
            )
        })
        .await
    }

    pub async fn failed_downloads(
        &self,
        account: AccountId,
    ) -> Result<Vec<FailedDownload>, StoreError> {
        self.call(move |c| {
            c.prepare(
                "SELECT d.track_id, t.name, t.artist_names, d.failure FROM downloads d
                 LEFT JOIN tracks t ON t.account_id = d.account_id AND t.id = d.track_id
                 WHERE d.account_id = ?1 AND d.state = 'failed'
                 ORDER BY t.name, d.track_id",
            )?
            .query_map([account], |r| {
                Ok(FailedDownload {
                    track_id: r.get(0)?,
                    name: r.get(1)?,
                    artist_names: r.get(2)?,
                    failure: r.get(3)?,
                })
            })?
            .collect()
        })
        .await
    }

    /// Puts back in the queue songs left mid-download by a crash or a stopped engine.
    pub async fn reset_interrupted(&self, account: AccountId) -> Result<(), StoreError> {
        self.call(move |c| {
            c.execute(
                "UPDATE downloads SET state = 'queued' WHERE account_id = ?1 AND state = 'downloading'",
                [account],
            )
            .map(|_| ())
        })
        .await?;
        self.bump(Topic::Downloads);
        Ok(())
    }

    /// Queues again the failed songs that have failed fewer than `max_attempts` times in a row.
    pub async fn requeue_retryable(
        &self,
        account: AccountId,
        max_attempts: u32,
    ) -> Result<(), StoreError> {
        self.call(move |c| {
            c.execute(
                "UPDATE downloads SET state = 'queued'
                 WHERE account_id = ?1 AND state = 'failed' AND attempts < ?2",
                (account, max_attempts),
            )
            .map(|_| ())
        })
        .await?;
        self.bump(Topic::Downloads);
        Ok(())
    }

    /// Queues every failed song again, with a fresh count of attempts.
    pub async fn requeue_all_failed(&self, account: AccountId) -> Result<(), StoreError> {
        self.call(move |c| {
            c.execute(
                "UPDATE downloads SET state = 'queued', attempts = 0 WHERE account_id = ?1 AND state = 'failed'",
                [account],
            )
            .map(|_| ())
        })
        .await?;
        self.bump(Topic::Downloads);
        Ok(())
    }

    pub async fn retryable_count(
        &self,
        account: AccountId,
        max_attempts: u32,
    ) -> Result<u32, StoreError> {
        self.call(move |c| {
            c.query_row(
                "SELECT COUNT(*) FROM downloads WHERE account_id = ?1 AND state = 'failed' AND attempts < ?2",
                (account, max_attempts),
                |r| r.get(0),
            )
        })
        .await
    }

    /// The song queued first, if it is still in the library.
    pub async fn next_queued(
        &self,
        account: AccountId,
    ) -> Result<Option<QueuedDownload>, StoreError> {
        self.call(move |c| {
            c.query_row(
                "SELECT d.track_id, t.name, d.attempts FROM downloads d
                 JOIN tracks t ON t.account_id = d.account_id AND t.id = d.track_id
                 WHERE d.account_id = ?1 AND d.state = 'queued'
                 ORDER BY d.rowid LIMIT 1",
                [account],
                |r| {
                    Ok(QueuedDownload {
                        track_id: r.get(0)?,
                        name: r.get(1)?,
                        attempts: r.get(2)?,
                    })
                },
            )
            .optional()
        })
        .await
    }

    /// Returns false when the song is no longer queued.
    pub async fn mark_downloading(
        &self,
        account: AccountId,
        track_id: &str,
    ) -> Result<bool, StoreError> {
        let track_id = track_id.to_owned();
        let changed = self
            .call(move |c| {
                c.execute(
                    "UPDATE downloads SET state = 'downloading'
                     WHERE account_id = ?1 AND track_id = ?2 AND state = 'queued'",
                    (account, &track_id),
                )
            })
            .await?;
        self.bump(Topic::Downloads);
        Ok(changed > 0)
    }

    /// Returns false when the download was removed meanwhile.
    pub async fn mark_done(
        &self,
        account: AccountId,
        track_id: &str,
        file_name: &str,
        size_bytes: i64,
        quality: DownloadQuality,
    ) -> Result<bool, StoreError> {
        let (track_id, file_name) = (track_id.to_owned(), file_name.to_owned());
        let changed = self
            .call(move |c| {
                c.execute(
                    "UPDATE downloads SET state = 'done', file_name = ?3, size_bytes = ?4, quality = ?5,
                       attempts = 0, failure = NULL
                     WHERE account_id = ?1 AND track_id = ?2",
                    (account, &track_id, &file_name, size_bytes, quality.as_str()),
                )
            })
            .await?;
        self.bump(Topic::Downloads);
        Ok(changed > 0)
    }

    pub async fn mark_failed(
        &self,
        account: AccountId,
        track_id: &str,
        attempts: u32,
        failure: &str,
    ) -> Result<(), StoreError> {
        let (track_id, failure) = (track_id.to_owned(), failure.to_owned());
        self.call(move |c| {
            c.execute(
                "UPDATE downloads SET state = 'failed', attempts = ?3, failure = ?4
                 WHERE account_id = ?1 AND track_id = ?2",
                (account, &track_id, attempts, &failure),
            )
            .map(|_| ())
        })
        .await?;
        self.bump(Topic::Downloads);
        Ok(())
    }

    /// Queues downloaded songs again from scratch, as when their file is gone.
    pub async fn requeue_downloads(
        &self,
        account: AccountId,
        track_ids: Vec<String>,
    ) -> Result<(), StoreError> {
        if track_ids.is_empty() {
            return Ok(());
        }
        self.call(move |c| {
            c.execute(
                "UPDATE downloads SET state = 'queued', file_name = NULL, size_bytes = NULL, quality = NULL,
                   attempts = 0, failure = NULL
                 WHERE account_id = ?1 AND track_id IN (SELECT value FROM json_each(?2))",
                (account, ids_json(&track_ids)),
            )
            .map(|_| ())
        })
        .await?;
        self.bump(Topic::Downloads);
        Ok(())
    }

    /// Cover art of every downloaded song and collection.
    pub async fn cover_keys(&self, account: AccountId) -> Result<Vec<CoverKey>, StoreError> {
        self.call(move |c| {
            c.prepare(
                "SELECT t.image_item_id, t.image_tag FROM downloads d
                 JOIN tracks t ON t.account_id = d.account_id AND t.id = d.track_id
                 WHERE d.account_id = ?1 AND t.image_item_id IS NOT NULL AND t.image_tag IS NOT NULL
                 UNION
                 SELECT a.id, a.image_tag FROM download_collections c
                 JOIN albums a ON a.account_id = c.account_id AND a.id = c.id
                 WHERE c.account_id = ?1 AND c.kind = 'album' AND a.image_tag IS NOT NULL
                 UNION
                 SELECT p.id, p.image_tag FROM download_collections c
                 JOIN playlists p ON p.account_id = c.account_id AND p.id = c.id
                 WHERE c.account_id = ?1 AND c.kind = 'playlist' AND p.image_tag IS NOT NULL",
            )?
            .query_map([account], |r| {
                Ok(CoverKey {
                    item_id: r.get(0)?,
                    tag: r.get(1)?,
                })
            })?
            .collect()
        })
        .await
    }

    /// Every account in the database, signed in or not.
    pub async fn account_ids(&self) -> Result<HashSet<AccountId>, StoreError> {
        self.call(|c| {
            c.prepare("SELECT id FROM accounts")?
                .query_map([], |r| r.get(0))?
                .collect()
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AccountKind, Session};

    async fn setup() -> (Store, AccountId) {
        let store = Store::open_in_memory().unwrap();
        let account = store
            .upsert_account(
                AccountKind::Jellyfin,
                &Session {
                    server_id: "srv".into(),
                    server_url: "http://h".into(),
                    server_name: "Home".into(),
                    user_id: "u1".into(),
                    user_name: "Ann".into(),
                },
            )
            .await
            .unwrap();
        (store, account)
    }

    async fn sql(store: &Store, sql: String) {
        store.call(move |c| c.execute_batch(&sql)).await.unwrap();
    }

    /// Album `al1` (t1, t2) and `al2` (t3), playlist `p` (t2, t3), and t4 a favourite alone.
    async fn library(store: &Store, a: AccountId) {
        sql(store, format!(
            "INSERT INTO albums (account_id, id, name, sort_name, artist_name, image_tag, is_favorite) VALUES
               ({a}, 'al1', 'Beta', 'beta', 'X', 'ta1', 0), ({a}, 'al2', 'Alpha', 'alpha', 'X', NULL, 0);
             INSERT INTO tracks (account_id, id, name, album_id, artist_names, image_item_id, image_tag, is_favorite) VALUES
               ({a}, 't1', 'One', 'al1', 'X', 'al1', 'ta1', 0),
               ({a}, 't2', 'Two', 'al1', 'X', 'al1', 'ta1', 0),
               ({a}, 't3', 'Three', 'al2', 'X', NULL, NULL, 0),
               ({a}, 't4', 'Four', NULL, 'Y', 't4', 'tt4', 1);
             INSERT INTO playlists (account_id, id, name, sort_name, image_tag) VALUES ({a}, 'p', 'Mix', 'mix', 'tp');
             INSERT INTO playlist_items VALUES ({a}, 'p', 0, 't2', {a}), ({a}, 'p', 1, 't3', {a});"
        ))
        .await;
    }

    async fn ids(store: &Store, a: AccountId) -> Vec<String> {
        let mut ids: Vec<String> = store
            .download_states(a)
            .await
            .unwrap()
            .into_keys()
            .collect();
        ids.sort();
        ids
    }

    #[tokio::test]
    async fn reconcile_queues_the_songs_of_downloaded_collections() {
        let (store, a) = setup().await;
        library(&store, a).await;
        store
            .add_collection(a, CollectionKind::Album, "al1", 1)
            .await
            .unwrap();
        store
            .add_collection(a, CollectionKind::Favourites, "ignored", 2)
            .await
            .unwrap();

        assert!(store.reconcile_downloads(a).await.unwrap().is_empty());

        assert_eq!(ids(&store, a).await, ["t1", "t2", "t4"]);
        assert!(
            store
                .download_states(a)
                .await
                .unwrap()
                .values()
                .all(|s| *s == DownloadState::Queued)
        );
        assert!(
            store
                .is_collection_downloaded(a, CollectionKind::Favourites, "")
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn a_song_in_two_downloaded_collections_survives_removing_one() {
        let (store, a) = setup().await;
        library(&store, a).await;
        store
            .add_collection(a, CollectionKind::Album, "al1", 1)
            .await
            .unwrap();
        store
            .add_collection(a, CollectionKind::Playlist, "p", 2)
            .await
            .unwrap();
        store.reconcile_downloads(a).await.unwrap();
        assert_eq!(ids(&store, a).await, ["t1", "t2", "t3"]);

        store
            .remove_collection(a, CollectionKind::Album, "al1")
            .await
            .unwrap();
        let mut removed = store.reconcile_downloads(a).await.unwrap();
        removed.sort();

        assert_eq!(removed, ["t1"]);
        assert_eq!(ids(&store, a).await, ["t2", "t3"]);
    }

    #[tokio::test]
    async fn a_playlist_losing_a_song_on_sync_makes_it_unwanted() {
        let (store, a) = setup().await;
        library(&store, a).await;
        store
            .add_collection(a, CollectionKind::Playlist, "p", 1)
            .await
            .unwrap();
        store.reconcile_downloads(a).await.unwrap();
        store
            .mark_done(a, "t3", "t3.orig", 10, DownloadQuality::Original)
            .await
            .unwrap();

        store
            .replace_playlist_items(a, "p".into(), vec!["t2".into()])
            .await
            .unwrap();

        assert_eq!(store.reconcile_downloads(a).await.unwrap(), ["t3"]);
        assert_eq!(ids(&store, a).await, ["t2"]);
    }

    #[tokio::test]
    async fn the_engine_queries_move_a_song_through_its_states() {
        let (store, a) = setup().await;
        library(&store, a).await;
        store
            .add_collection(a, CollectionKind::Album, "al1", 1)
            .await
            .unwrap();
        store.reconcile_downloads(a).await.unwrap();

        let next = store.next_queued(a).await.unwrap().unwrap();
        assert_eq!(
            next,
            QueuedDownload {
                track_id: "t1".into(),
                name: "One".into(),
                attempts: 0
            }
        );
        assert!(store.mark_downloading(a, "t1").await.unwrap());
        assert!(!store.mark_downloading(a, "t1").await.unwrap());
        assert_eq!(store.next_queued(a).await.unwrap().unwrap().track_id, "t2");

        store.reset_interrupted(a).await.unwrap();
        assert_eq!(store.next_queued(a).await.unwrap().unwrap().track_id, "t1");

        assert!(
            store
                .mark_done(a, "t1", "t1.opus128", 1234, DownloadQuality::Opus128)
                .await
                .unwrap()
        );
        store
            .mark_failed(a, "t2", 3, "The connection was lost.")
            .await
            .unwrap();
        assert_eq!(store.retryable_count(a, 3).await.unwrap(), 0);
        assert_eq!(store.retryable_count(a, 8).await.unwrap(), 1);
        assert!(store.next_queued(a).await.unwrap().is_none());

        let rows = store.all_downloads(a).await.unwrap();
        let done = rows.iter().find(|r| r.track_id == "t1").unwrap();
        assert_eq!(
            (
                done.state,
                done.file_name.as_deref(),
                done.size_bytes,
                done.quality
            ),
            (
                DownloadState::Done,
                Some("t1.opus128"),
                Some(1234),
                Some(DownloadQuality::Opus128)
            )
        );
        assert_eq!(
            store.done_files(a).await.unwrap(),
            HashMap::from([("t1".to_string(), "t1.opus128".to_string())])
        );
        assert_eq!(
            store.download_summary(a).await.unwrap(),
            DownloadSummary {
                queued: 0,
                downloading: 0,
                done: 1,
                failed: 1,
                done_bytes: 1234
            }
        );
        assert_eq!(
            store.failed_downloads(a).await.unwrap(),
            [FailedDownload {
                track_id: "t2".into(),
                name: Some("Two".into()),
                artist_names: Some("X".into()),
                failure: Some("The connection was lost.".into()),
            }]
        );

        store.requeue_retryable(a, 3).await.unwrap();
        assert!(store.next_queued(a).await.unwrap().is_none());
        store.requeue_retryable(a, 8).await.unwrap();
        assert_eq!(store.next_queued(a).await.unwrap().unwrap().attempts, 3);

        store.mark_failed(a, "t2", 8, "x").await.unwrap();
        store.requeue_all_failed(a).await.unwrap();
        assert_eq!(store.next_queued(a).await.unwrap().unwrap().attempts, 0);

        store.requeue_downloads(a, vec!["t1".into()]).await.unwrap();
        let t1 = store
            .all_downloads(a)
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.track_id == "t1")
            .unwrap();
        assert_eq!(
            (t1.state, t1.file_name, t1.quality),
            (DownloadState::Queued, None, None)
        );
    }

    #[tokio::test]
    async fn mark_done_reports_a_download_removed_meanwhile() {
        let (store, a) = setup().await;
        assert!(
            !store
                .mark_done(a, "gone", "gone.orig", 1, DownloadQuality::Original)
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn progress_counts_done_songs_of_each_kind_of_collection() {
        let (store, a) = setup().await;
        library(&store, a).await;
        sql(&store, format!(
            "INSERT INTO downloads (account_id, track_id, state) VALUES ({a}, 't2', 'done'), ({a}, 't4', 'queued');"
        ))
        .await;
        let progress = |kind, id: &'static str| {
            let store = store.clone();
            async move { store.collection_progress(a, kind, id).await.unwrap() }
        };
        assert_eq!(
            progress(CollectionKind::Album, "al1").await,
            CollectionProgress { total: 2, done: 1 }
        );
        assert_eq!(
            progress(CollectionKind::Playlist, "p").await,
            CollectionProgress { total: 2, done: 1 }
        );
        assert_eq!(
            progress(CollectionKind::Favourites, "").await,
            CollectionProgress { total: 1, done: 0 }
        );
        assert_eq!(
            progress(CollectionKind::Album, "none").await,
            CollectionProgress { total: 0, done: 0 }
        );
    }

    #[tokio::test]
    async fn collections_list_favourites_first_then_by_name_and_cover_keys_cover_them() {
        let (store, a) = setup().await;
        library(&store, a).await;
        for (kind, id) in [
            (CollectionKind::Album, "al1"),
            (CollectionKind::Playlist, "p"),
            (CollectionKind::Album, "al2"),
            (CollectionKind::Favourites, ""),
        ] {
            store.add_collection(a, kind, id, 1).await.unwrap();
        }
        let rows = store.collections(a).await.unwrap();
        let names: Vec<_> = rows.iter().map(|c| (c.kind, c.name.as_deref())).collect();
        assert_eq!(
            names,
            [
                (CollectionKind::Favourites, None),
                (CollectionKind::Album, Some("Alpha")),
                (CollectionKind::Album, Some("Beta")),
                (CollectionKind::Playlist, Some("Mix")),
            ]
        );

        store.reconcile_downloads(a).await.unwrap();
        let keys: HashSet<_> = store
            .cover_keys(a)
            .await
            .unwrap()
            .into_iter()
            .map(|k| (k.item_id, k.tag))
            .collect();
        let expected: HashSet<_> = [("al1", "ta1"), ("t4", "tt4"), ("p", "tp")]
            .into_iter()
            .map(|(i, t)| (i.to_string(), t.to_string()))
            .collect();
        assert_eq!(keys, expected);
    }

    #[tokio::test]
    async fn remove_all_forgets_collections_and_songs() {
        let (store, a) = setup().await;
        library(&store, a).await;
        store
            .add_collection(a, CollectionKind::Album, "al1", 1)
            .await
            .unwrap();
        store.reconcile_downloads(a).await.unwrap();

        store.remove_all_downloads(a).await.unwrap();

        assert!(store.collections(a).await.unwrap().is_empty());
        assert!(store.all_downloads(a).await.unwrap().is_empty());
        let local = store.local_account().await.unwrap();
        assert_eq!(
            store.account_ids().await.unwrap(),
            HashSet::from([a, local])
        );
    }
}
