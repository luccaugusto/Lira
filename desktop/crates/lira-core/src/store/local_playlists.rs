use rusqlite::Transaction;

use super::library::track_from_at;
use super::{Store, StoreError, Topic};
use crate::model::{AccountId, SourcedTrack, TrackRef};

fn append_items(
    tx: &Transaction,
    local: AccountId,
    playlist_id: &str,
    items: &[TrackRef],
) -> rusqlite::Result<()> {
    let start: i64 = tx.query_row(
        "SELECT COALESCE(MAX(position) + 1, 0) FROM playlist_items WHERE account_id = ?1 AND playlist_id = ?2",
        (local, playlist_id),
        |r| r.get(0),
    )?;
    let mut stmt = tx.prepare(
        "INSERT INTO playlist_items (account_id, playlist_id, position, track_id, item_account_id)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for (offset, item) in items.iter().enumerate() {
        stmt.execute((
            local,
            playlist_id,
            start + offset as i64,
            &item.id,
            item.account,
        ))?;
    }
    Ok(())
}

fn insert_playlist(
    tx: &Transaction,
    local: AccountId,
    id: &str,
    name: &str,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO playlists (account_id, id, name, sort_name) VALUES (?1, ?2, ?3, ?3)",
        (local, id, name),
    )
    .map(|_| ())
}

impl Store {
    /// Writes in one transaction and bumps `Topic::Library`.
    async fn write_local_playlist(
        &self,
        write: impl FnOnce(&Transaction) -> rusqlite::Result<()> + Send + 'static,
    ) -> Result<(), StoreError> {
        self.call(move |conn| {
            let tx = conn.transaction()?;
            write(&tx)?;
            tx.commit()
        })
        .await?;
        self.bump(Topic::Library);
        Ok(())
    }

    pub async fn create_local_playlist(
        &self,
        local: AccountId,
        id: String,
        name: String,
        items: Vec<TrackRef>,
    ) -> Result<(), StoreError> {
        self.write_local_playlist(move |tx| {
            insert_playlist(tx, local, &id, &name)?;
            append_items(tx, local, &id, &items)
        })
        .await
    }

    pub async fn append_local_playlist_items(
        &self,
        local: AccountId,
        id: String,
        items: Vec<TrackRef>,
    ) -> Result<(), StoreError> {
        self.write_local_playlist(move |tx| append_items(tx, local, &id, &items))
            .await
    }

    /// Removes the item at `position` and moves the ones after it up by one.
    pub async fn remove_local_playlist_item(
        &self,
        local: AccountId,
        id: String,
        position: i32,
    ) -> Result<(), StoreError> {
        self.write_local_playlist(move |tx| {
            tx.execute(
                "DELETE FROM playlist_items WHERE account_id = ?1 AND playlist_id = ?2 AND position = ?3",
                (local, &id, position),
            )?;
            // SQLite checks the primary key per row, so shifting in place could collide; go through negatives.
            tx.execute(
                "UPDATE playlist_items SET position = -position
                 WHERE account_id = ?1 AND playlist_id = ?2 AND position > ?3",
                (local, &id, position),
            )?;
            tx.execute(
                "UPDATE playlist_items SET position = -position - 1
                 WHERE account_id = ?1 AND playlist_id = ?2 AND position < 0",
                (local, &id),
            )?;
            Ok(())
        })
        .await
    }

    pub async fn rename_local_playlist(
        &self,
        local: AccountId,
        id: String,
        name: String,
    ) -> Result<(), StoreError> {
        self.write_local_playlist(move |tx| {
            tx.execute(
                "UPDATE playlists SET name = ?3, sort_name = ?3 WHERE account_id = ?1 AND id = ?2",
                (local, &id, &name),
            )
            .map(|_| ())
        })
        .await
    }

    pub async fn delete_local_playlist(
        &self,
        local: AccountId,
        id: String,
    ) -> Result<(), StoreError> {
        self.write_local_playlist(move |tx| {
            tx.execute(
                "DELETE FROM playlist_items WHERE account_id = ?1 AND playlist_id = ?2",
                (local, &id),
            )?;
            tx.execute(
                "DELETE FROM playlists WHERE account_id = ?1 AND id = ?2",
                (local, &id),
            )?;
            Ok(())
        })
        .await
    }

    /// Creates local playlist `new_id`, named "<name> (local)", holding the items of `from`'s playlist followed
    /// by `extra`. Fails when the source playlist doesn't exist.
    pub async fn copy_to_local_playlist(
        &self,
        from: AccountId,
        playlist_id: String,
        local: AccountId,
        new_id: String,
        extra: Vec<TrackRef>,
    ) -> Result<(), StoreError> {
        self.write_local_playlist(move |tx| {
            let name: String = tx.query_row(
                "SELECT name FROM playlists WHERE account_id = ?1 AND id = ?2",
                (from, &playlist_id),
                |r| r.get(0),
            )?;
            let mut items = tx
                .prepare(
                    "SELECT item_account_id, track_id FROM playlist_items
                     WHERE account_id = ?1 AND playlist_id = ?2 ORDER BY position",
                )?
                .query_map((from, &playlist_id), |r| {
                    Ok(TrackRef {
                        account: r.get(0)?,
                        id: r.get(1)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            items.extend(extra);
            insert_playlist(tx, local, &new_id, &format!("{name} (local)"))?;
            append_items(tx, local, &new_id, &items)
        })
        .await
    }

    /// The local playlist's items in position order; `None` where the item's track row is gone.
    pub async fn local_playlist_items(
        &self,
        local: AccountId,
        id: String,
    ) -> Result<Vec<Option<SourcedTrack>>, StoreError> {
        self.call(move |c| {
            c.prepare(&format!(
                "SELECT i.item_account_id, {} FROM playlist_items i
                 LEFT JOIN tracks t ON t.account_id = i.item_account_id AND t.id = i.track_id
                 WHERE i.account_id = ?1 AND i.playlist_id = ?2 ORDER BY i.position",
                super::library::TRACK_COLS
            ))?
            .query_map((local, &id), |r| {
                let found: Option<String> = r.get(1)?;
                found
                    .map(|_| {
                        Ok(SourcedTrack {
                            account: r.get(0)?,
                            track: track_from_at(r, 1)?,
                        })
                    })
                    .transpose()
            })?
            .collect()
        })
        .await
    }
}
