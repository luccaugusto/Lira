use lira_core::model::{Album, AlbumCredit, Artist, Playlist, Track};
use lira_core::server::{LibraryKind, LibrarySource, RemoteItems, ServerError};
use lira_jellyfin::client::{DeviceInfo, JellyfinClient};
use lira_jellyfin::library::JellyfinLibrarySource;
use std::collections::HashSet;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const TRACKS: &str = include_str!("fixtures/items_tracks.json");
const PLAYLISTS: &str = include_str!("fixtures/items_playlists.json");
const ALBUMS: &str = include_str!("fixtures/items_albums.json");
const ALBUM_ARTISTS: &str = include_str!("fixtures/album_artists.json");
const PLAYLIST_ITEMS: &str = include_str!("fixtures/playlist_items.json");
const IDS_PAGE_1: &str = include_str!("fixtures/ids_page_1.json");
const IDS_PAGE_2: &str = include_str!("fixtures/ids_page_2.json");

fn source(base_url: &str) -> JellyfinLibrarySource {
    let device = DeviceInfo {
        name: "box".into(),
        id: "dev-1".into(),
        version: "0.1.0".into(),
    };
    let client = JellyfinClient::new(base_url, device, Some("tok".into()));
    JellyfinLibrarySource::new(client, "user1")
}

fn json(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.as_bytes().to_vec(), "application/json")
}

fn authorization_is(expected: &'static str) -> impl Fn(&Request) -> bool {
    move |request| {
        request
            .headers
            .get("Authorization")
            .is_some_and(|value| value.to_str().ok() == Some(expected))
    }
}

fn lacks_param(name: &'static str) -> impl Fn(&Request) -> bool {
    move |request| !request.url.query_pairs().any(|(key, _)| key == name)
}

fn tracks(items: RemoteItems) -> Vec<Track> {
    match items {
        RemoteItems::Tracks(tracks) => tracks,
        other => panic!("expected tracks, got {other:?}"),
    }
}

#[tokio::test]
async fn tracks_page_reads_total_server_time_and_maps_covers() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(authorization_is(
            "MediaBrowser Client=\"Lira\", Device=\"box\", DeviceId=\"dev-1\", Version=\"0.1.0\", Token=\"tok\"",
        ))
        .and(query_param("userId", "user1"))
        .and(query_param("includeItemTypes", "Audio"))
        .and(query_param("mediaTypes", "Audio"))
        .and(query_param("recursive", "true"))
        .and(query_param("fields", "SortName,DateCreated"))
        .and(query_param("enableUserData", "true"))
        .and(query_param("enableImages", "true"))
        .and(query_param("imageTypeLimit", "1"))
        .and(query_param("sortBy", "SortName"))
        .and(query_param("startIndex", "10"))
        .and(query_param("limit", "200"))
        .and(lacks_param("minDateLastSaved"))
        .respond_with(json(TRACKS).insert_header("Date", "Tue, 15 Nov 1994 08:12:31 GMT"))
        .expect(1)
        .mount(&mock)
        .await;

    let page = source(&mock.uri())
        .items(LibraryKind::Tracks, 10, 200, None)
        .await
        .unwrap();

    assert_eq!(page.total, 42);
    assert_eq!(page.server_time_ms, Some(784_887_151_000));
    assert_eq!(
        tracks(page.items),
        vec![
            Track {
                id: "t1".into(),
                name: "Own Cover".into(),
                album_id: Some("a1".into()),
                album_name: Some("Album One".into()),
                artist_names: "Band, Guest".into(),
                disc_number: Some(1),
                track_number: Some(3),
                duration_ms: Some(245_000),
                image_item_id: Some("t1".into()),
                image_tag: Some("owntag".into()),
                is_favorite: true,
                date_created: Some(1_709_634_030_123),
            },
            Track {
                id: "t2".into(),
                name: "Album Cover".into(),
                album_id: Some("a1".into()),
                album_name: Some("Album One".into()),
                artist_names: "Band".into(),
                disc_number: None,
                track_number: None,
                duration_ms: None,
                image_item_id: Some("a1".into()),
                image_tag: Some("albumtag".into()),
                is_favorite: false,
                date_created: Some(1_709_634_030_500),
            },
            Track {
                id: "t3".into(),
                name: "No Cover".into(),
                album_id: None,
                album_name: None,
                artist_names: String::new(),
                disc_number: None,
                track_number: None,
                duration_ms: None,
                image_item_id: None,
                image_tag: None,
                is_favorite: false,
                date_created: None,
            },
        ]
    );
}

#[tokio::test]
async fn changed_since_is_sent_as_utc_iso() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("minDateLastSaved", "2023-11-14T22:13:20Z"))
        .respond_with(json(TRACKS))
        .expect(1)
        .mount(&mock)
        .await;

    source(&mock.uri())
        .items(LibraryKind::Tracks, 0, 200, Some(1_700_000_000_000))
        .await
        .unwrap();
}

#[tokio::test]
async fn unparseable_date_header_is_ignored() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .respond_with(json(TRACKS).insert_header("Date", "yesterday-ish"))
        .mount(&mock)
        .await;

    let page = source(&mock.uri())
        .items(LibraryKind::Tracks, 0, 200, None)
        .await
        .unwrap();

    assert_eq!(page.server_time_ms, None);
}

#[tokio::test]
async fn video_playlists_are_dropped() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("includeItemTypes", "Playlist"))
        .and(lacks_param("mediaTypes"))
        .respond_with(json(PLAYLISTS))
        .mount(&mock)
        .await;

    let page = source(&mock.uri())
        .items(LibraryKind::Playlists, 0, 200, None)
        .await
        .unwrap();

    assert_eq!(
        page.items,
        RemoteItems::Playlists(vec![
            Playlist {
                id: "p1".into(),
                name: "Road Trip".into(),
                sort_name: "road trip".into(),
                image_tag: Some("ptag".into()),
            },
            Playlist {
                id: "p3".into(),
                name: "Mixed".into(),
                sort_name: "Mixed".into(),
                image_tag: None,
            },
        ])
    );
}

#[tokio::test]
async fn albums_map_artists_credits_and_dates() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("includeItemTypes", "MusicAlbum"))
        .respond_with(json(ALBUMS))
        .mount(&mock)
        .await;

    let page = source(&mock.uri())
        .items(LibraryKind::Albums, 0, 200, None)
        .await
        .unwrap();

    assert_eq!(
        page.items,
        RemoteItems::Albums(vec![
            (
                Album {
                    id: "a1".into(),
                    name: "Album One".into(),
                    sort_name: "album one".into(),
                    artist_name: "Band".into(),
                    year: Some(1999),
                    image_tag: Some("atag".into()),
                    is_favorite: true,
                    date_created: Some(1_577_934_245_000),
                },
                vec![
                    AlbumCredit {
                        album_id: "a1".into(),
                        artist_id: "ar1".into(),
                        position: 0
                    },
                    AlbumCredit {
                        album_id: "a1".into(),
                        artist_id: "ar2".into(),
                        position: 1
                    },
                ],
            ),
            (
                Album {
                    id: "a2".into(),
                    name: "Split".into(),
                    sort_name: "Split".into(),
                    artist_name: "X, Y".into(),
                    year: None,
                    image_tag: None,
                    is_favorite: false,
                    date_created: None,
                },
                vec![
                    AlbumCredit {
                        album_id: "a2".into(),
                        artist_id: "ar3".into(),
                        position: 0
                    },
                    AlbumCredit {
                        album_id: "a2".into(),
                        artist_id: "ar4".into(),
                        position: 1
                    },
                ],
            ),
        ])
    );
}

#[tokio::test]
async fn artists_come_from_album_artists_and_ignore_changed_since() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Artists/AlbumArtists"))
        .and(query_param("userId", "user1"))
        .and(query_param("fields", "SortName,DateCreated"))
        .and(query_param("sortBy", "SortName"))
        .and(query_param("enableUserData", "true"))
        .and(query_param("enableImages", "true"))
        .and(query_param("imageTypeLimit", "1"))
        .and(lacks_param("minDateLastSaved"))
        .respond_with(json(ALBUM_ARTISTS))
        .expect(1)
        .mount(&mock)
        .await;

    let page = source(&mock.uri())
        .items(LibraryKind::Artists, 0, 200, Some(1_700_000_000_000))
        .await
        .unwrap();

    assert_eq!(
        page.items,
        RemoteItems::Artists(vec![
            Artist {
                id: "ar1".into(),
                name: "Band".into(),
                sort_name: "band".into(),
                image_tag: Some("btag".into()),
                is_favorite: true,
            },
            Artist {
                id: "ar2".into(),
                name: "Guest".into(),
                sort_name: "Guest".into(),
                image_tag: None,
                is_favorite: false,
            },
        ])
    );
}

#[tokio::test]
async fn items_by_ids_filters_by_ids_and_skips_empty_requests() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("ids", "t1,t2"))
        .and(query_param("includeItemTypes", "Audio"))
        .respond_with(json(TRACKS))
        .expect(1)
        .mount(&mock)
        .await;
    let source = source(&mock.uri());

    let found = source
        .items_by_ids(LibraryKind::Tracks, &["t1".into(), "t2".into()])
        .await
        .unwrap();
    let none = source.items_by_ids(LibraryKind::Tracks, &[]).await.unwrap();

    assert_eq!(tracks(found).len(), 3);
    assert_eq!(none, RemoteItems::Tracks(vec![]));
}

#[tokio::test]
async fn ids_page_through_the_whole_library() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("includeItemTypes", "MusicAlbum"))
        .and(query_param("limit", "2000"))
        .and(query_param("enableUserData", "false"))
        .and(query_param("enableImages", "false"))
        .and(lacks_param("filters"))
        .and(query_param("sortBy", "SortName"))
        .and(query_param("startIndex", "0"))
        .respond_with(json(IDS_PAGE_1))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("startIndex", "2"))
        .respond_with(json(IDS_PAGE_2))
        .expect(1)
        .mount(&mock)
        .await;

    let ids = source(&mock.uri()).ids(LibraryKind::Albums).await.unwrap();

    assert_eq!(
        ids,
        HashSet::from(["a1".to_string(), "a2".to_string(), "a3".to_string()])
    );
}

#[tokio::test]
async fn playlist_ids_leave_out_video_playlists() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("includeItemTypes", "Playlist"))
        .respond_with(json(PLAYLISTS))
        .mount(&mock)
        .await;

    let ids = source(&mock.uri())
        .ids(LibraryKind::Playlists)
        .await
        .unwrap();

    assert_eq!(ids, HashSet::from(["p1".to_string(), "p3".to_string()]));
}

#[tokio::test]
async fn favorite_ids_filter_on_is_favorite() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Artists/AlbumArtists"))
        .and(query_param("filters", "IsFavorite"))
        .and(query_param("limit", "2000"))
        .respond_with(json(ALBUM_ARTISTS))
        .expect(1)
        .mount(&mock)
        .await;

    let ids = source(&mock.uri())
        .favorite_ids(LibraryKind::Artists)
        .await
        .unwrap();

    assert_eq!(ids, HashSet::from(["ar1".to_string(), "ar2".to_string()]));
}

#[tokio::test]
async fn playlist_track_ids_keep_order_and_repeats_and_skip_non_audio() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Playlists/p1/Items"))
        .and(query_param("userId", "user1"))
        .and(query_param("startIndex", "0"))
        .and(query_param("limit", "2000"))
        .and(query_param("enableImages", "false"))
        .and(query_param("enableUserData", "false"))
        .respond_with(json(PLAYLIST_ITEMS))
        .expect(1)
        .mount(&mock)
        .await;

    let ids = source(&mock.uri()).playlist_track_ids("p1").await.unwrap();

    assert_eq!(ids, vec!["t1", "t2", "t1"]);
}

#[tokio::test]
async fn failures_map_to_server_errors() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&mock)
        .await;

    let status = source(&mock.uri())
        .items(LibraryKind::Tracks, 0, 10, None)
        .await;
    let unreachable = source("http://127.0.0.1:1")
        .items(LibraryKind::Tracks, 0, 10, None)
        .await;

    assert!(matches!(status, Err(ServerError::Status(500))));
    assert!(matches!(unreachable, Err(ServerError::Unreachable)));
}
