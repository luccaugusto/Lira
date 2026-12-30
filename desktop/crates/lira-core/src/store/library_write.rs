use rusqlite::{Connection, OptionalExtension, Transaction};

use super::{Store, StoreError, Topic};
use crate::model::{AccountId, Album, AlbumCredit, Artist, Playlist, Track};
use crate::server::LibraryKind;

/// Where an account's incremental sync left off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncState {
    pub changes_since: Option<i64>,
    pub last_deletion_check: Option<i64>,
}

fn table(kind: LibraryKind) -> &'static str {
    match kind {
        LibraryKind::Artists => "artists",
        LibraryKind::Albums => "albums",
        LibraryKind::Tracks => "tracks",
        LibraryKind::Playlists => "playlists",
    }
}

fn delete_by_ids(
    tx: &Transaction,
    account: AccountId,
    table: &str,
    ids: &[String],
) -> rusqlite::Result<()> {
    let mut stmt = tx.prepare(&format!(
        "DELETE FROM {table} WHERE account_id = ?1 AND id = ?2"
    ))?;
    for id in ids {
        stmt.execute((account, id))?;
    }
    Ok(())
}

fn clear_children(
    tx: &Transaction,
    account: AccountId,
    kind: LibraryKind,
    ids: &[String],
) -> rusqlite::Result<()> {
    let sql = match kind {
        LibraryKind::Albums => "DELETE FROM album_artists WHERE account_id = ?1 AND album_id = ?2",
        LibraryKind::Playlists => {
            "DELETE FROM playlist_items WHERE account_id = ?1 AND playlist_id = ?2"
        }
        _ => return Ok(()),
    };
    let mut stmt = tx.prepare(sql)?;
    for id in ids {
        stmt.execute((account, id))?;
    }
    Ok(())
}

/// Whether an upsert of an existing row keeps its stored favourite flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum KeepFavorite {
    No,
    /// Local favourites live only in SQLite, so a rescan must not reset them.
    Yes,
}

impl KeepFavorite {
    fn assignment(self) -> &'static str {
        match self {
            KeepFavorite::No => ", is_favorite = excluded.is_favorite",
            KeepFavorite::Yes => "",
        }
    }
}

pub(super) fn upsert_artists_tx(
    tx: &Transaction,
    account: AccountId,
    artists: &[Artist],
    keep: KeepFavorite,
) -> rusqlite::Result<()> {
    let mut stmt = tx.prepare(&format!(
        "INSERT INTO artists (account_id, id, name, sort_name, image_tag, is_favorite)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (account_id, id) DO UPDATE SET
           name = excluded.name, sort_name = excluded.sort_name, image_tag = excluded.image_tag{}",
        keep.assignment()
    ))?;
    for a in artists {
        stmt.execute((
            account,
            &a.id,
            &a.name,
            &a.sort_name,
            &a.image_tag,
            a.is_favorite,
        ))?;
    }
    Ok(())
}

/// Saves the albums and replaces each one's artist credits.
pub(super) fn upsert_albums_tx(
    tx: &Transaction,
    account: AccountId,
    albums: &[(Album, Vec<AlbumCredit>)],
    keep: KeepFavorite,
) -> rusqlite::Result<()> {
    let mut upsert = tx.prepare(&format!(
        "INSERT INTO albums (account_id, id, name, sort_name, artist_name, year, image_tag, is_favorite, date_created)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (account_id, id) DO UPDATE SET
           name = excluded.name, sort_name = excluded.sort_name, artist_name = excluded.artist_name,
           year = excluded.year, image_tag = excluded.image_tag, date_created = excluded.date_created{}",
        keep.assignment()
    ))?;
    let mut clear =
        tx.prepare("DELETE FROM album_artists WHERE account_id = ?1 AND album_id = ?2")?;
    let mut credit = tx.prepare(
        "INSERT INTO album_artists (account_id, album_id, artist_id, position) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (account_id, album_id, artist_id) DO UPDATE SET position = excluded.position",
    )?;
    for (a, credits) in albums {
        upsert.execute((
            account,
            &a.id,
            &a.name,
            &a.sort_name,
            &a.artist_name,
            a.year,
            &a.image_tag,
            a.is_favorite,
            a.date_created,
        ))?;
        clear.execute((account, &a.id))?;
        for c in credits {
            credit.execute((account, &c.album_id, &c.artist_id, c.position))?;
        }
    }
    Ok(())
}

pub(super) fn upsert_tracks_tx(
    tx: &Transaction,
    account: AccountId,
    tracks: &[Track],
    keep: KeepFavorite,
) -> rusqlite::Result<()> {
    let mut stmt = tx.prepare(&format!(
        "INSERT INTO tracks (account_id, id, name, album_id, album_name, artist_names, disc_number,
           track_number, duration_ms, image_item_id, image_tag, is_favorite, date_created)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT (account_id, id) DO UPDATE SET
           name = excluded.name, album_id = excluded.album_id, album_name = excluded.album_name,
           artist_names = excluded.artist_names, disc_number = excluded.disc_number,
           track_number = excluded.track_number, duration_ms = excluded.duration_ms,
           image_item_id = excluded.image_item_id, image_tag = excluded.image_tag,
           date_created = excluded.date_created{}",
        keep.assignment()
    ))?;
    for t in tracks {
        stmt.execute((
            account,
            &t.id,
            &t.name,
            &t.album_id,
            &t.album_name,
            &t.artist_names,
            t.disc_number,
            t.track_number,
            t.duration_ms,
            &t.image_item_id,
            &t.image_tag,
            t.is_favorite,
            t.date_created,
        ))?;
    }
    Ok(())
}

/// Runs `write` in a transaction of its own.
fn in_tx(
    conn: &mut Connection,
    write: impl FnOnce(&Transaction) -> rusqlite::Result<()>,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    write(&tx)?;
    tx.commit()
}

impl Store {
    pub async fn upsert_artists(
        &self,
        account: AccountId,
        artists: Vec<Artist>,
    ) -> Result<(), StoreError> {
        self.call(move |conn| {
            in_tx(conn, |tx| {
                upsert_artists_tx(tx, account, &artists, KeepFavorite::No)
            })
        })
        .await?;
        self.bump(Topic::Library);
        Ok(())
    }

    /// Saves the albums and replaces each one's artist credits.
    pub async fn upsert_albums(
        &self,
        account: AccountId,
        albums: Vec<(Album, Vec<AlbumCredit>)>,
    ) -> Result<(), StoreError> {
        self.call(move |conn| {
            in_tx(conn, |tx| {
                upsert_albums_tx(tx, account, &albums, KeepFavorite::No)
            })
        })
        .await?;
        self.bump(Topic::Library);
        Ok(())
    }

    pub async fn upsert_tracks(
        &self,
        account: AccountId,
        tracks: Vec<Track>,
    ) -> Result<(), StoreError> {
        self.call(move |conn| {
            in_tx(conn, |tx| {
                upsert_tracks_tx(tx, account, &tracks, KeepFavorite::No)
            })
        })
        .await?;
        self.bump(Topic::Library);
        Ok(())
    }

    pub async fn upsert_playlists(
        &self,
        account: AccountId,
        playlists: Vec<Playlist>,
    ) -> Result<(), StoreError> {
        self.call(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    "INSERT INTO playlists (account_id, id, name, sort_name, image_tag)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (account_id, id) DO UPDATE SET
                       name = excluded.name, sort_name = excluded.sort_name, image_tag = excluded.image_tag",
                )?;
                for p in &playlists {
                    stmt.execute((account, &p.id, &p.name, &p.sort_name, &p.image_tag))?;
                }
            }
            tx.commit()
        })
        .await?;
        self.bump(Topic::Library);
        Ok(())
    }

    /// Deletes items of `kind`, with the album credits or playlist items that belong to them.
    pub async fn delete_library_items(
        &self,
        account: AccountId,
        kind: LibraryKind,
        ids: Vec<String>,
    ) -> Result<(), StoreError> {
        self.call(move |conn| {
            let tx = conn.transaction()?;
            clear_children(&tx, account, kind, &ids)?;
            delete_by_ids(&tx, account, table(kind), &ids)?;
            tx.commit()
        })
        .await?;
        self.bump(Topic::Library);
        Ok(())
    }

    pub async fn library_ids(
        &self,
        account: AccountId,
        kind: LibraryKind,
    ) -> Result<Vec<String>, StoreError> {
        self.call(move |conn| {
            conn.prepare(&format!(
                "SELECT id FROM {} WHERE account_id = ?1",
                table(kind)
            ))?
            .query_map([account], |r| r.get(0))?
            .collect()
        })
        .await
    }

    /// Ids of artists credited on an album but absent from the artists table.
    pub async fn missing_artist_ids(&self, account: AccountId) -> Result<Vec<String>, StoreError> {
        self.call(move |conn| {
            conn.prepare(
                "SELECT DISTINCT c.artist_id FROM album_artists c
                 WHERE c.account_id = ?1
                   AND NOT EXISTS (SELECT 1 FROM artists a WHERE a.account_id = c.account_id AND a.id = c.artist_id)",
            )?
            .query_map([account], |r| r.get(0))?
            .collect()
        })
        .await
    }

    /// Marks exactly `ids` as favourites among the items of `kind`; playlists have no flag and are ignored.
    pub async fn set_favorites(
        &self,
        account: AccountId,
        kind: LibraryKind,
        ids: Vec<String>,
    ) -> Result<(), StoreError> {
        if kind == LibraryKind::Playlists {
            return Ok(());
        }
        let json = serde_json::to_string(&ids).expect("string list serialises");
        self.call(move |conn| {
            conn.execute(
                &format!(
                    "UPDATE {} SET is_favorite = (id IN (SELECT value FROM json_each(?2)))
                     WHERE account_id = ?1 AND is_favorite IS NOT (id IN (SELECT value FROM json_each(?2)))",
                    table(kind)
                ),
                (account, json),
            )
            .map(|_| ())
        })
        .await?;
        self.bump(Topic::Library);
        Ok(())
    }

    /// Sets one item's favourite mark; playlists have no mark and are ignored.
    pub async fn set_favorite(
        &self,
        account: AccountId,
        kind: LibraryKind,
        id: String,
        on: bool,
    ) -> Result<(), StoreError> {
        if kind == LibraryKind::Playlists {
            return Ok(());
        }
        self.call(move |conn| {
            conn.execute(
                &format!(
                    "UPDATE {} SET is_favorite = ?3 WHERE account_id = ?1 AND id = ?2",
                    table(kind)
                ),
                (account, &id, on),
            )
            .map(|_| ())
        })
        .await?;
        self.bump(Topic::Library);
        Ok(())
    }

    /// Adds `track_ids` after the playlist's last item, in order.
    pub async fn append_playlist_items(
        &self,
        account: AccountId,
        playlist_id: String,
        track_ids: Vec<String>,
    ) -> Result<(), StoreError> {
        self.call(move |conn| {
            let tx = conn.transaction()?;
            let start: i64 = tx.query_row(
                "SELECT COALESCE(MAX(position) + 1, 0) FROM playlist_items WHERE account_id = ?1 AND playlist_id = ?2",
                (account, &playlist_id),
                |r| r.get(0),
            )?;
            {
                let mut stmt = tx.prepare(
                    "INSERT INTO playlist_items (account_id, playlist_id, position, track_id, item_account_id)
                     VALUES (?1, ?2, ?3, ?4, ?1)",
                )?;
                for (offset, track_id) in track_ids.iter().enumerate() {
                    stmt.execute((account, &playlist_id, start + offset as i64, track_id))?;
                }
            }
            tx.commit()
        })
        .await?;
        self.bump(Topic::Library);
        Ok(())
    }

    pub async fn replace_playlist_items(
        &self,
        account: AccountId,
        playlist_id: String,
        track_ids: Vec<String>,
    ) -> Result<(), StoreError> {
        self.call(move |conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "DELETE FROM playlist_items WHERE account_id = ?1 AND playlist_id = ?2",
                (account, &playlist_id),
            )?;
            {
                let mut stmt = tx.prepare(
                    "INSERT INTO playlist_items (account_id, playlist_id, position, track_id, item_account_id)
                     VALUES (?1, ?2, ?3, ?4, ?1)",
                )?;
                for (position, track_id) in track_ids.iter().enumerate() {
                    stmt.execute((account, &playlist_id, position as i64, track_id))?;
                }
            }
            tx.commit()
        })
        .await?;
        self.bump(Topic::Library);
        Ok(())
    }

    pub async fn sync_state(&self, account: AccountId) -> Result<Option<SyncState>, StoreError> {
        self.call(move |conn| {
            conn.query_row(
                "SELECT changes_since, last_deletion_check FROM sync_state WHERE account_id = ?1",
                [account],
                |r| {
                    Ok(SyncState {
                        changes_since: r.get(0)?,
                        last_deletion_check: r.get(1)?,
                    })
                },
            )
            .optional()
        })
        .await
    }

    pub async fn save_sync_state(
        &self,
        account: AccountId,
        state: SyncState,
    ) -> Result<(), StoreError> {
        self.call(move |conn| {
            conn.execute(
                "INSERT INTO sync_state (account_id, changes_since, last_deletion_check) VALUES (?1, ?2, ?3)
                 ON CONFLICT (account_id) DO UPDATE SET
                   changes_since = excluded.changes_since, last_deletion_check = excluded.last_deletion_check",
                (account, state.changes_since, state.last_deletion_check),
            )
            .map(|_| ())
        })
        .await
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::history::tests::add_account;

    pub(crate) fn track(id: &str) -> Track {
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

    pub(crate) async fn is_favorite(
        store: &Store,
        account: AccountId,
        kind: LibraryKind,
        id: &str,
    ) -> bool {
        let (sql, id) = (
            format!(
                "SELECT is_favorite FROM {} WHERE account_id = ?1 AND id = ?2",
                table(kind)
            ),
            id.to_owned(),
        );
        store
            .call(move |c| c.query_row(&sql, (account, &id), |r| r.get(0)))
            .await
            .unwrap()
    }

    /// The playlist's items as (position, track id), in position order.
    pub(crate) async fn playlist_items(
        store: &Store,
        account: AccountId,
        playlist_id: &str,
    ) -> Vec<(i64, String)> {
        let id = playlist_id.to_owned();
        store
            .call(move |c| {
                c.prepare(
                    "SELECT position, track_id FROM playlist_items
                     WHERE account_id = ?1 AND playlist_id = ?2 ORDER BY position",
                )?
                .query_map((account, &id), |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
            })
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn playlist_item_writes_name_the_items_account() {
        let store = Store::open_in_memory().unwrap();
        let account = add_account(&store, "u").await;
        store
            .append_playlist_items(account, "p1".into(), vec!["a".into()])
            .await
            .unwrap();
        store
            .replace_playlist_items(account, "p2".into(), vec!["b".into()])
            .await
            .unwrap();

        let owners: Vec<Option<AccountId>> = store
            .call(|c| {
                c.prepare("SELECT item_account_id FROM playlist_items ORDER BY playlist_id")?
                    .query_map([], |r| r.get(0))?
                    .collect()
            })
            .await
            .unwrap();
        assert_eq!(owners, [Some(account), Some(account)]);
    }

    fn items(pairs: &[(i64, &str)]) -> Vec<(i64, String)> {
        pairs.iter().map(|(p, id)| (*p, id.to_string())).collect()
    }

    #[tokio::test]
    async fn set_favorite_changes_one_item_and_bumps_the_library() {
        let store = Store::open_in_memory().unwrap();
        let account = add_account(&store, "user").await;
        store
            .upsert_tracks(account, vec![track("t1"), track("t2")])
            .await
            .unwrap();
        let changes = store.changes(Topic::Library);
        let before = *changes.borrow();

        store
            .set_favorite(account, LibraryKind::Tracks, "t1".into(), true)
            .await
            .unwrap();

        assert!(is_favorite(&store, account, LibraryKind::Tracks, "t1").await);
        assert!(!is_favorite(&store, account, LibraryKind::Tracks, "t2").await);
        assert!(*changes.borrow() > before);

        store
            .set_favorite(account, LibraryKind::Tracks, "t1".into(), false)
            .await
            .unwrap();
        assert!(!is_favorite(&store, account, LibraryKind::Tracks, "t1").await);
    }

    #[tokio::test]
    async fn set_favorite_touches_only_the_given_account() {
        let store = Store::open_in_memory().unwrap();
        let account = add_account(&store, "user").await;
        let other = add_account(&store, "other").await;
        store
            .upsert_tracks(account, vec![track("t1")])
            .await
            .unwrap();
        store.upsert_tracks(other, vec![track("t1")]).await.unwrap();

        store
            .set_favorite(account, LibraryKind::Tracks, "t1".into(), true)
            .await
            .unwrap();

        assert!(!is_favorite(&store, other, LibraryKind::Tracks, "t1").await);
    }

    #[tokio::test]
    async fn appended_items_follow_the_last_position() {
        let store = Store::open_in_memory().unwrap();
        let account = add_account(&store, "user").await;
        store
            .append_playlist_items(account, "p1".into(), vec!["a".into(), "b".into()])
            .await
            .unwrap();
        assert_eq!(
            playlist_items(&store, account, "p1").await,
            items(&[(0, "a"), (1, "b")])
        );

        store
            .append_playlist_items(account, "p1".into(), vec!["a".into(), "c".into()])
            .await
            .unwrap();
        assert_eq!(
            playlist_items(&store, account, "p1").await,
            items(&[(0, "a"), (1, "b"), (2, "a"), (3, "c")])
        );
    }
}
