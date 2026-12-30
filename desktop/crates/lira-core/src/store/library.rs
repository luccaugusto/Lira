use std::collections::{BTreeMap, HashMap};

use rusqlite::{Connection, Row, named_params};

use super::{Store, StoreError};
use crate::model::{AccountId, Album, Artist, Playlist, Track, TrackRef};

/// Narrows a list to favourites and/or to what is available offline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ListFilter {
    pub favorites_only: bool,
    pub downloaded_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistSummary {
    pub playlist: Playlist,
    pub track_count: i64,
    pub duration_ms: Option<i64>,
}

/// A playlist row of a track; the same track can appear at several positions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistTrack {
    pub position: i32,
    pub track: Track,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumDetail {
    pub album: Album,
    pub artists: Vec<Artist>,
    pub tracks: Vec<Track>,
}

/// `tracks` are the songs of `albums`, album by album in the same order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtistDetail {
    pub artist: Artist,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistDetail {
    pub summary: PlaylistSummary,
    pub tracks: Vec<PlaylistTrack>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Home {
    pub recent_albums: Vec<Album>,
    pub favorite_albums: Vec<Album>,
    pub playlists: Vec<PlaylistSummary>,
}

const HOME_LIMIT: i64 = 20;

pub(super) const ARTIST_COLS: &str = "a.id, a.name, a.sort_name, a.image_tag, a.is_favorite";
pub(super) const ALBUM_COLS: &str =
    "a.id, a.name, a.sort_name, a.artist_name, a.year, a.image_tag, a.is_favorite, a.date_created";
pub(super) const TRACK_COLS: &str = "t.id, t.name, t.album_id, t.album_name, t.artist_names, t.disc_number, t.track_number, t.duration_ms, t.image_item_id, t.image_tag, t.is_favorite, t.date_created";

pub(super) fn artist_from(r: &Row) -> rusqlite::Result<Artist> {
    Ok(Artist {
        id: r.get(0)?,
        name: r.get(1)?,
        sort_name: r.get(2)?,
        image_tag: r.get(3)?,
        is_favorite: r.get(4)?,
    })
}

pub(super) fn album_from(r: &Row) -> rusqlite::Result<Album> {
    Ok(Album {
        id: r.get(0)?,
        name: r.get(1)?,
        sort_name: r.get(2)?,
        artist_name: r.get(3)?,
        year: r.get(4)?,
        image_tag: r.get(5)?,
        is_favorite: r.get(6)?,
        date_created: r.get(7)?,
    })
}

pub(super) fn track_from_at(r: &Row, o: usize) -> rusqlite::Result<Track> {
    Ok(Track {
        id: r.get(o)?,
        name: r.get(o + 1)?,
        album_id: r.get(o + 2)?,
        album_name: r.get(o + 3)?,
        artist_names: r.get(o + 4)?,
        disc_number: r.get(o + 5)?,
        track_number: r.get(o + 6)?,
        duration_ms: r.get(o + 7)?,
        image_item_id: r.get(o + 8)?,
        image_tag: r.get(o + 9)?,
        is_favorite: r.get(o + 10)?,
        date_created: r.get(o + 11)?,
    })
}

pub(super) fn track_from(r: &Row) -> rusqlite::Result<Track> {
    track_from_at(r, 0)
}

const DONE_TRACK: &str = "EXISTS (SELECT 1 FROM downloads d WHERE d.account_id = t.account_id AND d.track_id = t.id AND d.state = 'done')";

/// Artists credited on some album; as in the Android app's Artists tab.
const ARTIST_WHERE: &str = "a.account_id = :account
    AND EXISTS (SELECT 1 FROM album_artists x WHERE x.account_id = a.account_id AND x.artist_id = a.id)
    AND (:fav = 0 OR a.is_favorite = 1)
    AND (:dl = 0 OR EXISTS (
        SELECT 1 FROM album_artists x
        JOIN tracks t ON t.account_id = x.account_id AND t.album_id = x.album_id
        WHERE x.account_id = a.account_id AND x.artist_id = a.id AND EXISTS (SELECT 1 FROM downloads d WHERE d.account_id = t.account_id AND d.track_id = t.id AND d.state = 'done')))";

const ALBUM_WHERE: &str = "a.account_id = :account
    AND (:fav = 0 OR a.is_favorite = 1)
    AND (:dl = 0 OR EXISTS (
        SELECT 1 FROM tracks t WHERE t.account_id = a.account_id AND t.album_id = a.id AND EXISTS (SELECT 1 FROM downloads d WHERE d.account_id = t.account_id AND d.track_id = t.id AND d.state = 'done')))";

fn track_where() -> String {
    format!(
        "t.account_id = :account AND (:fav = 0 OR t.is_favorite = 1) AND (:dl = 0 OR {DONE_TRACK})"
    )
}

const PLAYLIST_WHERE: &str = "p.account_id = :account
    AND (:dl = 0 OR EXISTS (
        SELECT 1 FROM playlist_items pi
        JOIN downloads d ON d.account_id = pi.account_id AND d.track_id = pi.track_id AND d.state = 'done'
        WHERE pi.account_id = p.account_id AND pi.playlist_id = p.id))";

const PLAYLIST_SELECT: &str =
    "SELECT p.id, p.name, p.sort_name, p.image_tag, COUNT(t.id), SUM(t.duration_ms)
    FROM playlists p
    LEFT JOIN playlist_items i ON i.account_id = p.account_id AND i.playlist_id = p.id
    LEFT JOIN tracks t ON t.account_id = i.account_id AND t.id = i.track_id";

fn playlist_summary_from(r: &Row) -> rusqlite::Result<PlaylistSummary> {
    Ok(PlaylistSummary {
        playlist: Playlist {
            id: r.get(0)?,
            name: r.get(1)?,
            sort_name: r.get(2)?,
            image_tag: r.get(3)?,
        },
        track_count: r.get(4)?,
        duration_ms: r.get(5)?,
    })
}

fn count(c: &Connection, sql: &str, p: &[(&str, &dyn rusqlite::ToSql)]) -> rusqlite::Result<i64> {
    c.query_row(sql, p, |r| r.get(0))
}

fn album_artists(c: &Connection, account: AccountId, album: &str) -> rusqlite::Result<Vec<Artist>> {
    c.prepare(&format!(
        "SELECT {ARTIST_COLS} FROM artists a
         JOIN album_artists x ON x.account_id = a.account_id AND x.artist_id = a.id
         WHERE a.account_id = ?1 AND x.album_id = ?2 ORDER BY x.position, a.id"
    ))?
    .query_map((account, album), artist_from)?
    .collect()
}

fn album_tracks(c: &Connection, account: AccountId, album: &str) -> rusqlite::Result<Vec<Track>> {
    c.prepare(&format!(
        "SELECT {TRACK_COLS} FROM tracks t WHERE t.account_id = ?1 AND t.album_id = ?2
         ORDER BY t.disc_number IS NULL, t.disc_number, t.track_number IS NULL, t.track_number, t.name, t.id"
    ))?
    .query_map((account, album), track_from)?
    .collect()
}

const ARTIST_ALBUM_ORDER: &str = "a.year IS NULL, a.year DESC, a.sort_name, a.id";

fn playlist_tracks(
    c: &Connection,
    account: AccountId,
    playlist: &str,
    offset: i64,
    limit: i64,
) -> rusqlite::Result<Vec<PlaylistTrack>> {
    c.prepare(&format!(
        "SELECT i.position, {TRACK_COLS} FROM playlist_items i
         JOIN tracks t ON t.account_id = i.account_id AND t.id = i.track_id
         WHERE i.account_id = ?1 AND i.playlist_id = ?2
         ORDER BY i.position LIMIT ?3 OFFSET ?4"
    ))?
    .query_map((account, playlist, limit, offset), |r| {
        Ok(PlaylistTrack {
            position: r.get(0)?,
            track: track_from_at(r, 1)?,
        })
    })?
    .collect()
}

fn playlist_summary(
    c: &Connection,
    account: AccountId,
    id: &str,
) -> rusqlite::Result<Option<PlaylistSummary>> {
    c.prepare(&format!(
        "{PLAYLIST_SELECT} WHERE p.account_id = ?1 AND p.id = ?2 GROUP BY p.id"
    ))?
    .query_map((account, id), playlist_summary_from)?
    .next()
    .transpose()
}

fn albums_where(
    c: &Connection,
    account: AccountId,
    filter: ListFilter,
    order: &str,
    offset: i64,
    limit: i64,
) -> rusqlite::Result<Vec<Album>> {
    c.prepare(&format!(
        "SELECT {ALBUM_COLS} FROM albums a WHERE {ALBUM_WHERE} ORDER BY {order} LIMIT :limit OFFSET :offset"
    ))?
    .query_map(
        named_params! {":account": account, ":fav": filter.favorites_only, ":dl": filter.downloaded_only, ":limit": limit, ":offset": offset},
        album_from,
    )?
    .collect()
}

impl Store {
    pub async fn count_artists(
        &self,
        account: AccountId,
        filter: ListFilter,
    ) -> Result<i64, StoreError> {
        self.call(move |c| {
            count(
                c,
                &format!("SELECT COUNT(*) FROM artists a WHERE {ARTIST_WHERE}"),
                named_params! {":account": account, ":fav": filter.favorites_only, ":dl": filter.downloaded_only},
            )
        })
        .await
    }

    /// Artists by `sort_name`, `limit` rows from `offset`.
    pub async fn artists(
        &self,
        account: AccountId,
        filter: ListFilter,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<Artist>, StoreError> {
        self.call(move |c| {
            c.prepare(&format!(
                "SELECT {ARTIST_COLS} FROM artists a WHERE {ARTIST_WHERE}
                 ORDER BY a.sort_name, a.id LIMIT :limit OFFSET :offset"
            ))?
            .query_map(
                named_params! {":account": account, ":fav": filter.favorites_only, ":dl": filter.downloaded_only, ":limit": limit, ":offset": offset},
                artist_from,
            )?
            .collect()
        })
        .await
    }

    pub async fn count_albums(
        &self,
        account: AccountId,
        filter: ListFilter,
    ) -> Result<i64, StoreError> {
        self.call(move |c| {
            count(
                c,
                &format!("SELECT COUNT(*) FROM albums a WHERE {ALBUM_WHERE}"),
                named_params! {":account": account, ":fav": filter.favorites_only, ":dl": filter.downloaded_only},
            )
        })
        .await
    }

    /// Albums by `sort_name`, `limit` rows from `offset`.
    pub async fn albums(
        &self,
        account: AccountId,
        filter: ListFilter,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<Album>, StoreError> {
        self.call(move |c| albums_where(c, account, filter, "a.sort_name, a.id", offset, limit))
            .await
    }

    pub async fn count_tracks(
        &self,
        account: AccountId,
        filter: ListFilter,
    ) -> Result<i64, StoreError> {
        self.call(move |c| {
            count(
                c,
                &format!("SELECT COUNT(*) FROM tracks t WHERE {}", track_where()),
                named_params! {":account": account, ":fav": filter.favorites_only, ":dl": filter.downloaded_only},
            )
        })
        .await
    }

    /// Tracks by name, `limit` rows from `offset`.
    pub async fn tracks(
        &self,
        account: AccountId,
        filter: ListFilter,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<Track>, StoreError> {
        self.call(move |c| {
            c.prepare(&format!(
                "SELECT {TRACK_COLS} FROM tracks t WHERE {}
                 ORDER BY t.name, t.id LIMIT :limit OFFSET :offset",
                track_where()
            ))?
            .query_map(
                named_params! {":account": account, ":fav": filter.favorites_only, ":dl": filter.downloaded_only, ":limit": limit, ":offset": offset},
                track_from,
            )?
            .collect()
        })
        .await
    }

    /// Playlists count; `downloaded_only` keeps those with at least one downloaded track.
    pub async fn count_playlists(
        &self,
        account: AccountId,
        downloaded_only: bool,
    ) -> Result<i64, StoreError> {
        self.call(move |c| {
            count(
                c,
                &format!("SELECT COUNT(*) FROM playlists p WHERE {PLAYLIST_WHERE}"),
                named_params! {":account": account, ":dl": downloaded_only},
            )
        })
        .await
    }

    pub async fn playlists(
        &self,
        account: AccountId,
        downloaded_only: bool,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<PlaylistSummary>, StoreError> {
        self.call(move |c| {
            c.prepare(&format!(
                "{PLAYLIST_SELECT} WHERE {PLAYLIST_WHERE}
                 GROUP BY p.id ORDER BY p.sort_name, p.id LIMIT :limit OFFSET :offset"
            ))?
            .query_map(
                named_params! {":account": account, ":dl": downloaded_only, ":limit": limit, ":offset": offset},
                playlist_summary_from,
            )?
            .collect()
        })
        .await
    }

    pub async fn count_playlist_tracks(
        &self,
        account: AccountId,
        playlist_id: &str,
    ) -> Result<i64, StoreError> {
        let id = playlist_id.to_owned();
        self.call(move |c| {
            count(
                c,
                "SELECT COUNT(*) FROM playlist_items i
                 JOIN tracks t ON t.account_id = i.account_id AND t.id = i.track_id
                 WHERE i.account_id = :account AND i.playlist_id = :id",
                named_params! {":account": account, ":id": id},
            )
        })
        .await
    }

    /// Playlist rows in position order, repeats included.
    pub async fn playlist_tracks(
        &self,
        account: AccountId,
        playlist_id: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<PlaylistTrack>, StoreError> {
        let id = playlist_id.to_owned();
        self.call(move |c| playlist_tracks(c, account, &id, offset, limit))
            .await
    }

    pub async fn album_detail(
        &self,
        account: AccountId,
        album_id: &str,
    ) -> Result<Option<AlbumDetail>, StoreError> {
        let id = album_id.to_owned();
        self.call(move |c| {
            let album = c
                .prepare(&format!(
                    "SELECT {ALBUM_COLS} FROM albums a WHERE a.account_id = ?1 AND a.id = ?2"
                ))?
                .query_map((account, &id), album_from)?
                .next()
                .transpose()?;
            let Some(album) = album else { return Ok(None) };
            Ok(Some(AlbumDetail {
                artists: album_artists(c, account, &id)?,
                tracks: album_tracks(c, account, &id)?,
                album,
            }))
        })
        .await
    }

    pub async fn artist_detail(
        &self,
        account: AccountId,
        artist_id: &str,
    ) -> Result<Option<ArtistDetail>, StoreError> {
        let id = artist_id.to_owned();
        self.call(move |c| {
            let artist = c
                .prepare(&format!(
                    "SELECT {ARTIST_COLS} FROM artists a WHERE a.account_id = ?1 AND a.id = ?2"
                ))?
                .query_map((account, &id), artist_from)?
                .next()
                .transpose()?;
            let Some(artist) = artist else { return Ok(None) };
            let albums = c
                .prepare(&format!(
                    "SELECT {ALBUM_COLS} FROM albums a
                     JOIN album_artists x ON x.account_id = a.account_id AND x.album_id = a.id
                     WHERE a.account_id = ?1 AND x.artist_id = ?2 ORDER BY {ARTIST_ALBUM_ORDER}"
                ))?
                .query_map((account, &id), album_from)?
                .collect::<Result<Vec<_>, _>>()?;
            let tracks = c
                .prepare(&format!(
                    "SELECT {TRACK_COLS} FROM tracks t
                     JOIN albums a ON a.account_id = t.account_id AND a.id = t.album_id
                     JOIN album_artists x ON x.account_id = a.account_id AND x.album_id = a.id
                     WHERE t.account_id = ?1 AND x.artist_id = ?2
                     ORDER BY {ARTIST_ALBUM_ORDER},
                        t.disc_number IS NULL, t.disc_number, t.track_number IS NULL, t.track_number, t.name, t.id"
                ))?
                .query_map((account, &id), track_from)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Some(ArtistDetail {
                artist,
                albums,
                tracks,
            }))
        })
        .await
    }

    pub async fn playlist_detail(
        &self,
        account: AccountId,
        playlist_id: &str,
    ) -> Result<Option<PlaylistDetail>, StoreError> {
        let id = playlist_id.to_owned();
        self.call(move |c| {
            let Some(summary) = playlist_summary(c, account, &id)? else {
                return Ok(None);
            };
            Ok(Some(PlaylistDetail {
                tracks: playlist_tracks(c, account, &id, 0, -1)?,
                summary,
            }))
        })
        .await
    }

    /// Recently added albums, favourite albums and playlists, 20 each.
    pub async fn home(&self, account: AccountId) -> Result<Home, StoreError> {
        self.call(move |c| {
            let recent_albums = albums_where(
                c,
                account,
                ListFilter::default(),
                "a.date_created IS NULL, a.date_created DESC, a.id",
                0,
                HOME_LIMIT,
            )?;
            let favorite_albums = albums_where(
                c,
                account,
                ListFilter {
                    favorites_only: true,
                    downloaded_only: false,
                },
                "a.sort_name, a.id",
                0,
                HOME_LIMIT,
            )?;
            let playlists = c
                .prepare(&format!(
                    "{PLAYLIST_SELECT} WHERE {PLAYLIST_WHERE}
                     GROUP BY p.id ORDER BY p.sort_name, p.id LIMIT :limit"
                ))?
                .query_map(
                    named_params! {":account": account, ":dl": false, ":limit": HOME_LIMIT},
                    playlist_summary_from,
                )?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Home {
                recent_albums,
                favorite_albums,
                playlists,
            })
        })
        .await
    }
}

impl Store {
    /// The tracks the refs name, of whichever account; refs whose track is gone are left out.
    pub async fn sourced_tracks(
        &self,
        refs: &[TrackRef],
    ) -> Result<HashMap<TrackRef, Track>, StoreError> {
        let mut by_account: BTreeMap<AccountId, Vec<String>> = BTreeMap::new();
        for r in refs {
            by_account.entry(r.account).or_default().push(r.id.clone());
        }
        let mut found = HashMap::with_capacity(refs.len());
        for (account, ids) in by_account {
            for track in self.tracks_by_ids(account, ids).await? {
                let r = TrackRef {
                    account,
                    id: track.id.clone(),
                };
                found.insert(r, track);
            }
        }
        Ok(found)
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

    async fn sql(store: &Store, sql: String) {
        store.call(move |c| c.execute_batch(&sql)).await.unwrap();
    }

    fn all() -> ListFilter {
        ListFilter::default()
    }

    #[tokio::test]
    async fn offset_paging_is_stable_under_sort_name_ties() {
        let (store, a, _) = setup().await;
        let mut s = String::new();
        for i in (0..7).rev() {
            s += &format!(
                "INSERT INTO albums (account_id, id, name, sort_name, artist_name, is_favorite) VALUES ({a}, 'al{i}', 'Same', 'same', 'X', 0);"
            );
        }
        sql(&store, s).await;
        let mut paged = vec![];
        for offset in (0..7).step_by(3) {
            paged.extend(store.albums(a, all(), offset, 3).await.unwrap());
        }
        let ids: Vec<_> = paged.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["al0", "al1", "al2", "al3", "al4", "al5", "al6"]);
        assert_eq!(store.count_albums(a, all()).await.unwrap(), 7);
    }

    #[tokio::test]
    async fn favourites_filter_applies_to_lists_and_counts() {
        let (store, a, _) = setup().await;
        sql(&store, format!(
            "INSERT INTO artists (account_id, id, name, sort_name, is_favorite) VALUES ({a}, 'ar1', 'One', 'one', 1), ({a}, 'ar2', 'Two', 'two', 0);
             INSERT INTO albums (account_id, id, name, sort_name, artist_name, is_favorite) VALUES ({a}, 'al1', 'A', 'a', 'One', 1), ({a}, 'al2', 'B', 'b', 'Two', 0);
             INSERT INTO album_artists VALUES ({a}, 'al1', 'ar1', 0), ({a}, 'al2', 'ar2', 0);
             INSERT INTO tracks (account_id, id, name, artist_names, is_favorite) VALUES ({a}, 't1', 'x', 'One', 1), ({a}, 't2', 'y', 'Two', 0);"
        )).await;
        let fav = ListFilter {
            favorites_only: true,
            downloaded_only: false,
        };
        assert_eq!(store.count_artists(a, fav).await.unwrap(), 1);
        assert_eq!(store.artists(a, fav, 0, 10).await.unwrap()[0].id, "ar1");
        assert_eq!(store.albums(a, fav, 0, 10).await.unwrap().len(), 1);
        assert_eq!(store.tracks(a, fav, 0, 10).await.unwrap()[0].id, "t1");
        assert_eq!(store.count_tracks(a, all()).await.unwrap(), 2);
        assert_eq!(store.home(a).await.unwrap().favorite_albums.len(), 1);
    }

    #[tokio::test]
    async fn downloaded_only_uses_done_downloads() {
        let (store, a, _) = setup().await;
        sql(&store, format!(
            "INSERT INTO artists (account_id, id, name, sort_name, is_favorite) VALUES ({a}, 'ar1', 'One', 'one', 0), ({a}, 'ar2', 'Two', 'two', 0);
             INSERT INTO albums (account_id, id, name, sort_name, artist_name, is_favorite) VALUES ({a}, 'al1', 'A', 'a', 'One', 0), ({a}, 'al2', 'B', 'b', 'Two', 0);
             INSERT INTO album_artists VALUES ({a}, 'al1', 'ar1', 0), ({a}, 'al2', 'ar2', 0);
             INSERT INTO tracks (account_id, id, name, album_id, artist_names, is_favorite) VALUES ({a}, 't1', 'x', 'al1', 'One', 0), ({a}, 't2', 'y', 'al2', 'Two', 0);
             INSERT INTO playlists (account_id, id, name, sort_name) VALUES ({a}, 'p1', 'P1', 'p1'), ({a}, 'p2', 'P2', 'p2');
             INSERT INTO playlist_items VALUES ({a}, 'p1', 0, 't1', {a}), ({a}, 'p2', 0, 't2', {a});
             INSERT INTO downloads (account_id, track_id, state) VALUES ({a}, 't1', 'done'), ({a}, 't2', 'queued');"
        )).await;
        let dl = ListFilter {
            favorites_only: false,
            downloaded_only: true,
        };
        assert_eq!(store.artists(a, dl, 0, 10).await.unwrap().len(), 1);
        assert_eq!(store.count_artists(a, dl).await.unwrap(), 1);
        assert_eq!(store.albums(a, dl, 0, 10).await.unwrap()[0].id, "al1");
        assert_eq!(store.tracks(a, dl, 0, 10).await.unwrap()[0].id, "t1");
        assert_eq!(
            store.playlists(a, true, 0, 10).await.unwrap()[0]
                .playlist
                .id,
            "p1"
        );
        assert_eq!(store.count_playlists(a, true).await.unwrap(), 1);
        assert_eq!(store.count_playlists(a, false).await.unwrap(), 2);
    }

    #[tokio::test]
    async fn playlist_keeps_repeats_in_position_order() {
        let (store, a, _) = setup().await;
        sql(&store, format!(
            "INSERT INTO tracks (account_id, id, name, artist_names, is_favorite, duration_ms) VALUES ({a}, 't1', 'x', 'A', 0, 1000), ({a}, 't2', 'y', 'A', 0, 2000);
             INSERT INTO playlists (account_id, id, name, sort_name) VALUES ({a}, 'p', 'P', 'p');
             INSERT INTO playlist_items VALUES ({a}, 'p', 0, 't2', {a}), ({a}, 'p', 1, 't1', {a}), ({a}, 'p', 2, 't2', {a});"
        )).await;
        let d = store.playlist_detail(a, "p").await.unwrap().unwrap();
        let ids: Vec<_> = d
            .tracks
            .iter()
            .map(|t| (t.position, t.track.id.as_str()))
            .collect();
        assert_eq!(ids, [(0, "t2"), (1, "t1"), (2, "t2")]);
        assert_eq!(
            (d.summary.track_count, d.summary.duration_ms),
            (3, Some(5000))
        );
        assert_eq!(store.count_playlist_tracks(a, "p").await.unwrap(), 3);
        let page = store.playlist_tracks(a, "p", 1, 1).await.unwrap();
        assert_eq!(page[0].track.id, "t1");
    }

    #[tokio::test]
    async fn album_detail_orders_tracks_and_credits() {
        let (store, a, _) = setup().await;
        sql(&store, format!(
            "INSERT INTO artists (account_id, id, name, sort_name, is_favorite) VALUES ({a}, 'ar1', 'One', 'one', 0), ({a}, 'ar2', 'Two', 'two', 0);
             INSERT INTO albums (account_id, id, name, sort_name, artist_name, is_favorite) VALUES ({a}, 'al', 'A', 'a', 'Two & One', 0);
             INSERT INTO album_artists VALUES ({a}, 'al', 'ar1', 1), ({a}, 'al', 'ar2', 0);
             INSERT INTO tracks (account_id, id, name, album_id, artist_names, is_favorite, disc_number, track_number) VALUES
               ({a}, 'd2t1', 'c', 'al', 'x', 0, 2, 1), ({a}, 'd1t2', 'b', 'al', 'x', 0, 1, 2), ({a}, 'd1t1', 'a', 'al', 'x', 0, 1, 1);"
        )).await;
        let d = store.album_detail(a, "al").await.unwrap().unwrap();
        let t: Vec<_> = d.tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(t, ["d1t1", "d1t2", "d2t1"]);
        let ar: Vec<_> = d.artists.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ar, ["ar2", "ar1"]);
        let ad = store.artist_detail(a, "ar1").await.unwrap().unwrap();
        assert_eq!((ad.albums.len(), ad.tracks.len()), (1, 3));
        assert!(store.album_detail(a, "none").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn home_lists_recent_albums_newest_first_up_to_20() {
        let (store, a, _) = setup().await;
        let mut s = String::new();
        for i in 0..25 {
            s += &format!(
                "INSERT INTO albums (account_id, id, name, sort_name, artist_name, is_favorite, date_created) VALUES ({a}, 'al{i}', 'N', 'n', 'X', 0, {i});"
            );
        }
        sql(&store, s).await;
        let h = store.home(a).await.unwrap();
        assert_eq!(h.recent_albums.len(), 20);
        assert_eq!(h.recent_albums[0].id, "al24");
    }

    #[tokio::test]
    async fn other_accounts_rows_are_never_returned() {
        let (store, a, b) = setup().await;
        sql(&store, format!(
            "INSERT INTO artists (account_id, id, name, sort_name, is_favorite) VALUES ({b}, 'ar', 'One', 'one', 1);
             INSERT INTO albums (account_id, id, name, sort_name, artist_name, is_favorite, date_created) VALUES ({b}, 'al', 'A', 'a', 'One', 1, 5);
             INSERT INTO album_artists VALUES ({b}, 'al', 'ar', 0);
             INSERT INTO tracks (account_id, id, name, album_id, artist_names, is_favorite) VALUES ({b}, 't', 'x', 'al', 'One', 1);
             INSERT INTO playlists (account_id, id, name, sort_name) VALUES ({b}, 'p', 'P', 'p');
             INSERT INTO playlist_items VALUES ({b}, 'p', 0, 't', {b});"
        )).await;
        assert_eq!(store.count_artists(a, all()).await.unwrap(), 0);
        assert_eq!(store.count_albums(a, all()).await.unwrap(), 0);
        assert_eq!(store.count_tracks(a, all()).await.unwrap(), 0);
        assert_eq!(store.count_playlists(a, false).await.unwrap(), 0);
        assert!(store.album_detail(a, "al").await.unwrap().is_none());
        assert!(store.artist_detail(a, "ar").await.unwrap().is_none());
        assert!(store.playlist_detail(a, "p").await.unwrap().is_none());
        assert!(
            store
                .playlist_tracks(a, "p", 0, 10)
                .await
                .unwrap()
                .is_empty()
        );
        let h = store.home(a).await.unwrap();
        assert!(
            h.recent_albums.is_empty() && h.favorite_albums.is_empty() && h.playlists.is_empty()
        );
        assert_eq!(store.count_albums(b, all()).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn sourced_tracks_finds_tracks_of_every_account_and_leaves_out_missing_ones() {
        let (store, a, _) = setup().await;
        let local = store.local_account().await.unwrap();
        let track = crate::store::library_write::tests::track;
        store.upsert_tracks(a, vec![track("j")]).await.unwrap();
        store.upsert_tracks(local, vec![track("l")]).await.unwrap();
        let r = |account, id: &str| TrackRef {
            account,
            id: id.into(),
        };

        let found = store
            .sourced_tracks(&[r(a, "j"), r(local, "l"), r(a, "gone"), r(local, "j")])
            .await
            .unwrap();

        assert_eq!(found.len(), 2);
        assert_eq!(found[&r(a, "j")], track("j"));
        assert_eq!(found[&r(local, "l")], track("l"));
    }
}
