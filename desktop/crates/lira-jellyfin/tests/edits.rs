use lira_core::server::{FavoriteServer, PlaylistServer, ServerError};
use lira_jellyfin::client::{DeviceInfo, JellyfinClient};
use lira_jellyfin::edits::JellyfinEdits;
use serde_json::json;
use wiremock::matchers::{body_json, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const TRACK: &str = "0123456789abcdef0123456789abcdef";
const OTHER: &str = "fedcba9876543210fedcba9876543210";
const PLAYLIST: &str = "aaaaaaaabbbbccccddddeeeeeeeeeeee";

fn edits(base_url: &str) -> JellyfinEdits {
    let device = DeviceInfo {
        name: "box".into(),
        id: "dev-1".into(),
        version: "0.1.0".into(),
    };
    JellyfinEdits::new(
        JellyfinClient::new(base_url, device, Some("tok".into())),
        "user1",
    )
}

fn has_token(request: &Request) -> bool {
    request
        .headers
        .get("Authorization")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.ends_with(", Token=\"tok\""))
}

#[tokio::test]
async fn favourite_on_posts_and_off_deletes() {
    let mock = MockServer::start().await;
    for verb in ["POST", "DELETE"] {
        Mock::given(method(verb))
            .and(path(format!("/UserFavoriteItems/{TRACK}")))
            .and(query_param("userId", "user1"))
            .and(has_token)
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "IsFavorite": verb == "POST" })),
            )
            .expect(1)
            .mount(&mock)
            .await;
    }
    let edits = edits(&mock.uri());

    edits.set_favorite(TRACK, true).await.unwrap();
    edits.set_favorite(TRACK, false).await.unwrap();
}

#[tokio::test]
async fn a_refused_favourite_is_an_error() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&mock)
        .await;

    assert_eq!(
        edits(&mock.uri()).set_favorite(TRACK, true).await,
        Err(ServerError::Status(403))
    );
}

#[tokio::test]
async fn an_unreachable_server_is_unreachable() {
    assert_eq!(
        edits("http://127.0.0.1:9").set_favorite(TRACK, true).await,
        Err(ServerError::Unreachable)
    );
}

#[tokio::test]
async fn create_sends_an_audio_playlist_and_returns_its_id_as_given() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/Playlists"))
        .and(has_token)
        .and(body_json(json!({
            "Name": "Road trip",
            "Ids": [TRACK, OTHER],
            "UserId": "user1",
            "MediaType": "Audio",
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "Id": PLAYLIST })))
        .expect(1)
        .mount(&mock)
        .await;

    let id = edits(&mock.uri())
        .create("Road trip", &[TRACK.into(), OTHER.into()])
        .await
        .unwrap();

    assert_eq!(id, PLAYLIST);
}

#[tokio::test]
async fn a_refused_create_is_an_error() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&mock)
        .await;

    assert_eq!(
        edits(&mock.uri()).create("Mix", &[]).await,
        Err(ServerError::Status(500))
    );
}

#[tokio::test]
async fn add_sends_the_ids_comma_separated() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/Playlists/{PLAYLIST}/Items")))
        .and(query_param("ids", format!("{TRACK},{OTHER}")))
        .and(query_param("userId", "user1"))
        .and(has_token)
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&mock)
        .await;

    edits(&mock.uri())
        .add(PLAYLIST, &[TRACK.into(), OTHER.into()])
        .await
        .unwrap();
}

#[tokio::test]
async fn a_long_add_is_sent_in_batches_in_order() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/Playlists/{PLAYLIST}/Items")))
        .respond_with(ResponseTemplate::new(204))
        .expect(2)
        .mount(&mock)
        .await;
    let ids: Vec<String> = (0..150).map(|i| format!("{i:032x}")).collect();

    edits(&mock.uri()).add(PLAYLIST, &ids).await.unwrap();

    let sent: Vec<String> = mock
        .received_requests()
        .await
        .unwrap()
        .iter()
        .flat_map(|request| {
            request
                .url
                .query_pairs()
                .filter(|(key, _)| key == "ids")
                .flat_map(|(_, value)| value.split(',').map(str::to_owned).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(sent, ids);
}

#[tokio::test]
async fn a_refused_add_is_an_error() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&mock)
        .await;

    assert_eq!(
        edits(&mock.uri()).add(PLAYLIST, &[TRACK.into()]).await,
        Err(ServerError::Status(401))
    );
}
