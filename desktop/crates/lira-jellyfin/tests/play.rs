use lira_core::model::PlayReport;
use lira_core::server::{PlayHistoryServer, PlayReportServer, ServerError};
use lira_jellyfin::client::{DeviceInfo, JellyfinClient};
use lira_jellyfin::play::JellyfinPlayServer;
use serde_json::json;
use wiremock::matchers::{body_json, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const TRACK: &str = "0123456789abcdef0123456789abcdef";

fn server(base_url: &str) -> JellyfinPlayServer {
    let device = DeviceInfo {
        name: "box".into(),
        id: "dev-1".into(),
        version: "0.1.0".into(),
    };
    JellyfinPlayServer::new(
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
async fn start_and_progress_reports_send_the_position_in_ticks() {
    let mock = MockServer::start().await;
    for (endpoint, paused) in [
        ("/Sessions/Playing", false),
        ("/Sessions/Playing/Progress", true),
    ] {
        Mock::given(method("POST"))
            .and(path(endpoint))
            .and(has_token)
            .and(body_json(json!({
                "ItemId": TRACK,
                "PositionTicks": 12_340_000,
                "IsPaused": paused,
                "CanSeek": true,
                "IsMuted": false,
                "PlayMethod": "DirectPlay",
                "RepeatMode": "RepeatNone",
                "PlaybackOrder": "Default",
            })))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&mock)
            .await;
    }
    let server = server(&mock.uri());

    server
        .send(&PlayReport::Started {
            track_id: TRACK.into(),
            position_ms: 1_234,
            is_paused: false,
        })
        .await
        .unwrap();
    server
        .send(&PlayReport::Progress {
            track_id: TRACK.into(),
            position_ms: 1_234,
            is_paused: true,
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn stop_report_sends_the_last_position() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/Sessions/Playing/Stopped"))
        .and(has_token)
        .and(body_json(json!({
            "ItemId": TRACK,
            "PositionTicks": 600_000_000,
            "Failed": false,
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&mock)
        .await;

    server(&mock.uri())
        .send(&PlayReport::Stopped {
            track_id: TRACK.into(),
            position_ms: 60_000,
            duration_ms: Some(60_000),
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_refused_report_is_an_error() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&mock)
        .await;

    let result = server(&mock.uri())
        .send(&PlayReport::Started {
            track_id: TRACK.into(),
            position_ms: 0,
            is_paused: false,
        })
        .await;

    assert_eq!(result, Err(ServerError::Status(500)));
}

#[tokio::test]
async fn an_unreachable_server_is_unreachable() {
    let result = server("http://127.0.0.1:9").mark_played(TRACK, 0).await;
    assert_eq!(result, Err(ServerError::Unreachable));
}

#[tokio::test]
async fn mark_played_sends_the_utc_date() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/UserPlayedItems/{TRACK}")))
        .and(has_token)
        .and(query_param("userId", "user1"))
        .and(query_param("datePlayed", "2023-11-14T22:13:20.5Z"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&mock)
        .await;

    server(&mock.uri())
        .mark_played(TRACK, 1_700_000_000_500)
        .await
        .unwrap();
}

#[tokio::test]
async fn mark_played_counts_a_deleted_song_as_done() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&mock)
        .await;

    assert_eq!(server(&mock.uri()).mark_played(TRACK, 0).await, Ok(()));
}

#[tokio::test]
async fn mark_played_fails_on_other_errors() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&mock)
        .await;

    assert_eq!(
        server(&mock.uri()).mark_played(TRACK, 0).await,
        Err(ServerError::Status(503))
    );
}
