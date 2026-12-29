use super::library::{ALBUM_COLS, ARTIST_COLS, TRACK_COLS, album_from, artist_from, track_from};
use super::{Store, StoreError};
use crate::model::{AccountId, Album, Artist, Track};
use crate::search::fts_match_query;

const SEARCH_LIMIT: i64 = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchResults {
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
}

impl Store {
    /// Prefix search over names, up to 20 hits per kind, best match first.
    pub async fn search(
        &self,
        account: AccountId,
        input: &str,
    ) -> Result<SearchResults, StoreError> {
        let Some(query) = fts_match_query(input) else {
            return Ok(SearchResults::default());
        };
        self.call(move |c| {
            let artists = c
                .prepare(&format!(
                    "SELECT {ARTIST_COLS} FROM artists_fts f JOIN artists a ON a.pk = f.rowid
                     WHERE artists_fts MATCH ?1 AND a.account_id = ?2
                     ORDER BY f.rank, a.sort_name, a.id LIMIT ?3"
                ))?
                .query_map((&query, account, SEARCH_LIMIT), artist_from)?
                .collect::<Result<_, _>>()?;
            let albums = c
                .prepare(&format!(
                    "SELECT {ALBUM_COLS} FROM albums_fts f JOIN albums a ON a.pk = f.rowid
                     WHERE albums_fts MATCH ?1 AND a.account_id = ?2
                     ORDER BY f.rank, a.sort_name, a.id LIMIT ?3"
                ))?
                .query_map((&query, account, SEARCH_LIMIT), album_from)?
                .collect::<Result<_, _>>()?;
            let tracks = c
                .prepare(&format!(
                    "SELECT {TRACK_COLS} FROM tracks_fts f JOIN tracks t ON t.pk = f.rowid
                     WHERE tracks_fts MATCH ?1 AND t.account_id = ?2
                     ORDER BY f.rank, t.name, t.id LIMIT ?3"
                ))?
                .query_map((&query, account, SEARCH_LIMIT), track_from)?
                .collect::<Result<_, _>>()?;
            Ok(SearchResults {
                artists,
                albums,
                tracks,
            })
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AccountKind, Session};

    async fn setup() -> (Store, AccountId, AccountId) {
        let store = Store::open_in_memory().unwrap();
        let mut ids = vec![];
        for user in ["u1", "u2"] {
            let s = Session {
                server_id: "srv".into(),
                server_url: "http://h".into(),
                server_name: "Home".into(),
                user_id: user.into(),
                user_name: user.into(),
            };
            ids.push(
                store
                    .upsert_account(AccountKind::Jellyfin, &s)
                    .await
                    .unwrap(),
            );
        }
        (store, ids[0], ids[1])
    }

    #[tokio::test]
    async fn words_match_word_starts_across_name_and_artist() {
        let (store, a, _) = setup().await;
        store
            .call(move |c| {
                c.execute_batch(&format!(
                    "INSERT INTO albums (account_id, id, name, sort_name, artist_name, is_favorite) VALUES ({a}, 'al', 'Abbey Road', 'abbey road', 'The Beatles', 0);
                     INSERT INTO albums (account_id, id, name, sort_name, artist_name, is_favorite) VALUES ({a}, 'al2', 'Revolver', 'revolver', 'The Beatles', 0);
                     INSERT INTO tracks (account_id, id, name, album_name, artist_names, is_favorite) VALUES ({a}, 't', 'Come Together', 'Abbey Road', 'The Beatles', 0);"
                ))
            })
            .await
            .unwrap();
        let r = store.search(a, "beat ab").await.unwrap();
        assert_eq!(r.albums.len(), 1);
        assert_eq!(r.albums[0].name, "Abbey Road");
        assert_eq!(r.tracks[0].id, "t");
    }

    #[tokio::test]
    async fn accents_are_ignored() {
        let (store, a, _) = setup().await;
        store
            .call(move |c| {
                c.execute_batch(&format!(
                    "INSERT INTO artists (account_id, id, name, sort_name, is_favorite) VALUES ({a}, 'ar', 'Café', 'cafe', 0);"
                ))
            })
            .await
            .unwrap();
        assert_eq!(store.search(a, "cafe").await.unwrap().artists.len(), 1);
        assert_eq!(store.search(a, "CAFÉ").await.unwrap().artists.len(), 1);
    }

    #[tokio::test]
    async fn results_are_capped_and_scoped_to_the_account() {
        let (store, a, b) = setup().await;
        store
            .call(move |c| {
                for i in 0..30 {
                    c.execute(
                        "INSERT INTO tracks (account_id, id, name, artist_names, is_favorite) VALUES (?1, ?2, 'song', 'x', 0)",
                        (a, format!("t{i}")),
                    )?;
                }
                c.execute(
                    "INSERT INTO tracks (account_id, id, name, artist_names, is_favorite) VALUES (?1, 'other', 'song', 'x', 0)",
                    [b],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let r = store.search(a, "song").await.unwrap();
        assert_eq!(r.tracks.len(), 20);
        assert!(r.tracks.iter().all(|t| t.id != "other"));
        assert_eq!(store.search(b, "song").await.unwrap().tracks.len(), 1);
        assert_eq!(
            store.search(a, "?!").await.unwrap(),
            SearchResults::default()
        );
    }
}
