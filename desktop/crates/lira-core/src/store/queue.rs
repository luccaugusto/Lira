use std::collections::HashSet;

use rusqlite::OptionalExtension;

use super::library::{TRACK_COLS, track_from};
use super::{Store, StoreError, Topic};
use crate::model::{AccountId, Track, TrackRef};
use crate::queue::PlayQueue;

const IDS_PER_QUERY: usize = 500;

/// The play queue as saved: track refs only, and where to resume the current song.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedQueue {
    pub queue: PlayQueue<TrackRef>,
    pub position_ms: i64,
}

impl Store {
    pub async fn save_queue(
        &self,
        queue: &PlayQueue<TrackRef>,
        position_ms: i64,
    ) -> Result<(), StoreError> {
        let json = serde_json::to_string(queue).expect("a queue of track refs always serializes");
        self.call(move |conn| {
            conn.execute(
                "INSERT INTO queue_state (id, queue_json, position_ms) VALUES (1, ?1, ?2)
                 ON CONFLICT (id) DO UPDATE SET
                   queue_json = excluded.queue_json, position_ms = excluded.position_ms",
                (&json, position_ms),
            )
            .map(|_| ())
        })
        .await?;
        self.bump(Topic::Queue);
        Ok(())
    }

    pub async fn save_queue_position(&self, position_ms: i64) -> Result<(), StoreError> {
        self.call(move |conn| {
            conn.execute("UPDATE queue_state SET position_ms = ?1", [position_ms])
                .map(|_| ())
        })
        .await
    }

    /// The saved queue; `None` when there is none or it can't be read back.
    pub async fn saved_queue(&self) -> Result<Option<SavedQueue>, StoreError> {
        let row: Option<(String, i64)> = self
            .call(|conn| {
                conn.query_row("SELECT queue_json, position_ms FROM queue_state", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()
            })
            .await?;
        Ok(row.and_then(|(json, position_ms)| {
            let queue = serde_json::from_str::<PlayQueue<TrackRef>>(&json).ok()?;
            is_consistent(&queue).then_some(SavedQueue { queue, position_ms })
        }))
    }

    /// The account's tracks among `ids`, in no particular order; unknown ids are left out.
    pub async fn tracks_by_ids(
        &self,
        account: AccountId,
        ids: Vec<String>,
    ) -> Result<Vec<Track>, StoreError> {
        self.call(move |conn| {
            let mut tracks = Vec::with_capacity(ids.len());
            for chunk in ids.chunks(IDS_PER_QUERY) {
                let placeholders = vec!["?"; chunk.len()].join(", ");
                let sql = format!(
                    "SELECT {TRACK_COLS} FROM tracks t WHERE t.account_id = ? AND t.id IN ({placeholders})"
                );
                let params = std::iter::once(&account as &dyn rusqlite::ToSql)
                    .chain(chunk.iter().map(|id| id as &dyn rusqlite::ToSql));
                let mut stmt = conn.prepare(&sql)?;
                for track in stmt.query_map(rusqlite::params_from_iter(params), track_from)? {
                    tracks.push(track?);
                }
            }
            Ok(tracks)
        })
        .await
    }
}

/// Whether the queue's indexes hold together, so reading it can't panic.
fn is_consistent<T>(queue: &PlayQueue<T>) -> bool {
    let len = queue.source.len();
    let permutation = queue.order.len() == len
        && queue.order.iter().all(|&i| i < len)
        && queue.order.iter().collect::<HashSet<_>>().len() == len;
    let position_ok = if len == 0 {
        queue.position == 0
    } else {
        queue.position < len
    };
    permutation && position_ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AccountKind, Session};
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    async fn store_with_account() -> (Store, AccountId) {
        let store = Store::open_in_memory().unwrap();
        let session = Session {
            server_id: "srv".into(),
            server_url: "http://h".into(),
            server_name: "Home".into(),
            user_id: "u1".into(),
            user_name: "Ann".into(),
        };
        let id = store
            .upsert_account(AccountKind::Jellyfin, &session)
            .await
            .unwrap();
        (store, id)
    }

    fn r(account: AccountId, id: &str) -> TrackRef {
        TrackRef {
            account,
            id: id.into(),
        }
    }

    /// Songs of two accounts, the current one a local song.
    fn queue(jellyfin: AccountId, local: AccountId) -> PlayQueue<TrackRef> {
        PlayQueue::default()
            .start(
                vec![r(jellyfin, "a"), r(local, "b"), r(jellyfin, "c")],
                Some(1),
                Some("Album".into()),
                &mut StdRng::seed_from_u64(0),
            )
            .add(vec![r(local, "x")])
    }

    async fn write_json(store: &Store, json: &str) {
        let json = json.to_owned();
        store
            .call(move |c| {
                c.execute(
                    "INSERT INTO queue_state (id, queue_json, position_ms) VALUES (1, ?1, 7)",
                    [&json],
                )
                .map(|_| ())
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_saved_queue_of_both_sources_and_its_position_come_back() {
        let (store, account) = store_with_account().await;
        let local = store.local_account().await.unwrap();
        store
            .save_queue(&queue(account, local), 1_000)
            .await
            .unwrap();
        store.save_queue_position(2_500).await.unwrap();

        let saved = store.saved_queue().await.unwrap().unwrap();
        assert_eq!(saved.queue, queue(account, local));
        assert_eq!(saved.position_ms, 2_500);
    }

    #[tokio::test]
    async fn saving_again_replaces_the_queue() {
        let (store, account) = store_with_account().await;
        let local = store.local_account().await.unwrap();
        store
            .save_queue(&queue(account, local), 1_000)
            .await
            .unwrap();
        let other = queue(local, local);
        store.save_queue(&other, 0).await.unwrap();

        let saved = store.saved_queue().await.unwrap().unwrap();
        assert_eq!((saved.queue, saved.position_ms), (other, 0));
    }

    #[tokio::test]
    async fn no_saved_queue_is_none() {
        let (store, _) = store_with_account().await;
        store.save_queue_position(2_500).await.unwrap();
        assert_eq!(store.saved_queue().await.unwrap(), None);
    }

    #[tokio::test]
    async fn unreadable_json_is_none() {
        let (store, _) = store_with_account().await;
        write_json(&store, "{not json").await;
        assert_eq!(store.saved_queue().await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_queue_whose_indexes_are_out_of_range_is_none() {
        let mut bad_position = queue(1, 2);
        bad_position.position = 9;
        let mut bad_order = queue(1, 2);
        bad_order.order = vec![0, 1, 7];
        let mut repeated = queue(1, 2);
        repeated.order = vec![0, 0, 1];
        for bad in [bad_position, bad_order, repeated] {
            let (store, _) = store_with_account().await;
            write_json(&store, &serde_json::to_string(&bad).unwrap()).await;
            assert_eq!(store.saved_queue().await.unwrap(), None);
        }
    }

    #[tokio::test]
    async fn tracks_by_ids_finds_known_tracks_across_chunks() {
        let (store, account) = store_with_account().await;
        let tracks: Vec<Track> = (0..600)
            .map(|i| Track {
                id: format!("id-{i}"),
                name: format!("Song {i}"),
                album_id: None,
                album_name: None,
                artist_names: "A".into(),
                disc_number: None,
                track_number: None,
                duration_ms: None,
                image_item_id: None,
                image_tag: None,
                is_favorite: false,
                date_created: None,
            })
            .collect();
        store.upsert_tracks(account, tracks).await.unwrap();

        let mut ids: Vec<String> = (0..600).map(|i| format!("id-{i}")).collect();
        ids.push("gone".into());
        let found = store.tracks_by_ids(account, ids).await.unwrap();
        assert_eq!(found.len(), 600);
    }
}
