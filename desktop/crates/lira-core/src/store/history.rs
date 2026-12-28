use super::{Store, StoreError};
use crate::model::AccountId;

/// A song played to the end while the server couldn't be told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPlay {
    pub id: i64,
    pub track_id: String,
    /// Epoch milliseconds when the song finished.
    pub played_at: i64,
}

impl Store {
    pub async fn add_pending_play(
        &self,
        account: AccountId,
        track_id: &str,
        played_at: i64,
    ) -> Result<(), StoreError> {
        let track_id = track_id.to_owned();
        self.call(move |conn| {
            conn.execute(
                "INSERT INTO pending_plays (account_id, track_id, played_at) VALUES (?1, ?2, ?3)",
                (account, &track_id, played_at),
            )
            .map(|_| ())
        })
        .await
    }

    /// The account's oldest `limit` pending plays, oldest first.
    pub async fn oldest_pending_plays(
        &self,
        account: AccountId,
        limit: u32,
    ) -> Result<Vec<PendingPlay>, StoreError> {
        self.call(move |conn| {
            conn.prepare(
                "SELECT id, track_id, played_at FROM pending_plays
                 WHERE account_id = ?1 ORDER BY id LIMIT ?2",
            )?
            .query_map((account, limit), |r| {
                Ok(PendingPlay {
                    id: r.get(0)?,
                    track_id: r.get(1)?,
                    played_at: r.get(2)?,
                })
            })?
            .collect()
        })
        .await
    }

    pub async fn delete_pending_play(&self, id: i64) -> Result<(), StoreError> {
        self.call(move |conn| {
            conn.execute("DELETE FROM pending_plays WHERE id = ?1", [id])
                .map(|_| ())
        })
        .await
    }
}
