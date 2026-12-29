use futures::StreamExt;
use lira_core::server::ServerReachability;
use lira_jellyfin::client::{DeviceInfo, JellyfinClient};
use lira_jellyfin::connect::{
    JellyfinReachability, QuickConnectState, ServerInfo, ServerLookup, SignInResult,
};
use std::time::Duration;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn authorization_is(expected: String) -> impl Fn(&Request) -> bool {
    move |request| {
        request
            .headers
            .get("Authorization")
            .is_some_and(|value| value.to_str().ok() == Some(expected.as_str()))
    }
}

const PUBLIC_INFO: &str = include_str!("fixtures/public_info.json");
const AUTH_RESULT: &str = include_str!("fixtures/auth_result.json");
const QC_WAITING: &str = include_str!("fixtures/qc_waiting.json");
const QC_APPROVED: &str = include_str!("fixtures/qc_approved.json");

fn device() -> DeviceInfo {
    DeviceInfo {
        name: "box".into(),
        id: "dev-1".into(),
        version: "0.1.0".into(),
    }
}

fn client(token: Option<&str>) -> JellyfinClient {
    JellyfinClient::with_quick_connect_interval(
        "http://unused.invalid",
        device(),
        token.map(str::to_string),
        Duration::from_millis(5),
    )
}

fn json(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.as_bytes().to_vec(), "application/json")
}

fn server_info(mock: &MockServer) -> ServerInfo {
    ServerInfo {
        url: mock.uri(),
        id: "abc123server".into(),
        name: "Home Jelly".into(),
    }
}

#[tokio::test]
async fn failed_https_candidate_falls_back_to_http() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/System/Info/Public"))
        .respond_with(json(PUBLIC_INFO))
        .mount(&mock)
        .await;
    let http_url = mock.uri();
    let https_url = http_url.replace("http://", "https://");

    let lookup = client(None)
        .find_server_among(&[https_url, http_url.clone()])
        .await;

    assert_eq!(
        lookup,
        ServerLookup::Found(ServerInfo {
            url: http_url,
            id: "abc123server".into(),
            name: "Home Jelly".into(),
        })
    );
}

#[tokio::test]
async fn invalid_address_and_unreachable_server() {
    let c = client(None);
    assert_eq!(
        c.find_server("my server").await,
        ServerLookup::InvalidAddress
    );
    assert_eq!(
        c.find_server_among(&["http://127.0.0.1:1".to_string()])
            .await,
        ServerLookup::NotFound
    );
}

#[tokio::test]
async fn unauthorized_is_invalid_credentials() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/Users/AuthenticateByName"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&mock)
        .await;

    let result = client(None).sign_in(&server_info(&mock), "u", "bad").await;

    assert_eq!(result, SignInResult::InvalidCredentials);
}

#[tokio::test]
async fn password_sign_in_returns_session_and_token() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/Users/AuthenticateByName"))
        .respond_with(json(AUTH_RESULT))
        .mount(&mock)
        .await;
    let server = server_info(&mock);

    let result = client(None).sign_in(&server, "lucca", "pw").await;

    let SignInResult::Success(session, token) = result else {
        panic!("expected success, got {result:?}");
    };
    assert_eq!(token.expose(), "tok-xyz");
    assert_eq!(session.user_name, "lucca");
    assert_eq!(session.user_id, "0a1b2c3d4e5f60718293a4b5c6d7e8f9");
    assert_eq!(session.server_url, server.url);
    assert_eq!(session.server_id, "abc123server");
}

#[tokio::test]
async fn refused_connection_is_unreachable() {
    let server = ServerInfo {
        url: "http://127.0.0.1:1".into(),
        id: "x".into(),
        name: "x".into(),
    };
    assert_eq!(
        client(None).sign_in(&server, "u", "p").await,
        SignInResult::Unreachable
    );
}

#[tokio::test]
async fn quick_connect_waits_then_authenticates() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/QuickConnect/Initiate"))
        .respond_with(json(QC_WAITING))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/QuickConnect/Connect"))
        .and(query_param("secret", "s3cret"))
        .respond_with(json(QC_WAITING))
        .up_to_n_times(2)
        .with_priority(1)
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/QuickConnect/Connect"))
        .respond_with(json(QC_APPROVED))
        .with_priority(2)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/Users/AuthenticateWithQuickConnect"))
        .respond_with(json(AUTH_RESULT))
        .mount(&mock)
        .await;

    let states: Vec<_> = client(None)
        .quick_connect(&server_info(&mock))
        .collect()
        .await;

    assert_eq!(states.len(), 2);
    assert_eq!(states[0], QuickConnectState::Waiting("123456".into()));
    let QuickConnectState::Done(SignInResult::Success(session, token)) = &states[1] else {
        panic!("expected success, got {:?}", states[1]);
    };
    assert_eq!(token.expose(), "tok-xyz");
    assert_eq!(session.user_name, "lucca");
}

async fn mount_initiate(mock: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/QuickConnect/Initiate"))
        .respond_with(json(QC_WAITING))
        .mount(mock)
        .await;
}

#[tokio::test]
async fn quick_connect_keeps_polling_through_server_errors() {
    let mock = MockServer::start().await;
    mount_initiate(&mock).await;
    Mock::given(method("GET"))
        .and(path("/QuickConnect/Connect"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(4)
        .with_priority(1)
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/QuickConnect/Connect"))
        .respond_with(json(QC_APPROVED))
        .with_priority(2)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/Users/AuthenticateWithQuickConnect"))
        .respond_with(json(AUTH_RESULT))
        .mount(&mock)
        .await;

    let states: Vec<_> = client(None)
        .quick_connect(&server_info(&mock))
        .collect()
        .await;

    assert!(
        matches!(
            states.last(),
            Some(QuickConnectState::Done(SignInResult::Success(..)))
        ),
        "{states:?}"
    );
}

#[tokio::test]
async fn quick_connect_gives_up_after_five_failed_polls() {
    let mock = MockServer::start().await;
    mount_initiate(&mock).await;
    Mock::given(method("GET"))
        .and(path("/QuickConnect/Connect"))
        .respond_with(ResponseTemplate::new(500))
        .expect(5)
        .mount(&mock)
        .await;

    let states: Vec<_> = client(None)
        .quick_connect(&server_info(&mock))
        .collect()
        .await;

    assert_eq!(
        states.last(),
        Some(&QuickConnectState::Done(SignInResult::Failed(
            "The server answered with HTTP 500.".into()
        )))
    );
}

#[tokio::test]
async fn quick_connect_reports_an_expired_code() {
    for status in [404, 401] {
        let mock = MockServer::start().await;
        mount_initiate(&mock).await;
        Mock::given(method("GET"))
            .and(path("/QuickConnect/Connect"))
            .respond_with(ResponseTemplate::new(status))
            .expect(1)
            .mount(&mock)
            .await;

        let states: Vec<_> = client(None)
            .quick_connect(&server_info(&mock))
            .collect()
            .await;

        assert_eq!(
            states.last(),
            Some(&QuickConnectState::Done(SignInResult::Failed(
                "The Quick Connect code expired. Start Quick Connect again.".into()
            ))),
            "HTTP {status}"
        );
    }
}

#[tokio::test]
async fn quick_connect_enabled_is_false_on_error() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/QuickConnect/Enabled"))
        .respond_with(json("true"))
        .mount(&mock)
        .await;
    let c = client(None);
    assert!(c.quick_connect_enabled(&server_info(&mock)).await);

    let dead = ServerInfo {
        url: "http://127.0.0.1:1".into(),
        id: "x".into(),
        name: "x".into(),
    };
    assert!(!c.quick_connect_enabled(&dead).await);
}

#[tokio::test]
async fn requests_carry_the_authorization_header() {
    let mock = MockServer::start().await;
    let anonymous =
        r#"MediaBrowser Client="Lira", Device="box", DeviceId="dev-1", Version="0.1.0""#;
    let signed_in = format!(r#"{anonymous}, Token="secret-token""#);
    Mock::given(method("GET"))
        .and(path("/System/Info/Public"))
        .and(authorization_is(anonymous.to_string()))
        .respond_with(json(PUBLIC_INFO))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/Sessions/Logout"))
        .and(authorization_is(signed_in))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&mock)
        .await;

    let c = client(None);
    c.set_base_url(mock.uri());
    assert!(matches!(
        c.find_server_among(&[mock.uri()]).await,
        ServerLookup::Found(_)
    ));
    c.set_token(Some("secret-token".into()));
    c.sign_out().await;
}

#[tokio::test]
async fn a_server_that_answers_is_reachable() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/System/Info/Public"))
        .respond_with(json(PUBLIC_INFO))
        .mount(&mock)
        .await;
    let c = client(Some("tok"));
    c.set_base_url(mock.uri());

    assert!(JellyfinReachability::new(c).check().await);
}

#[tokio::test]
async fn a_failing_refusing_or_missing_server_is_unreachable() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/System/Info/Public"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&mock)
        .await;
    let c = client(Some("tok"));

    c.set_base_url(mock.uri());
    assert!(!JellyfinReachability::new(c.clone()).check().await);

    c.set_base_url("http://127.0.0.1:1");
    assert!(!JellyfinReachability::new(c.clone()).check().await);

    c.set_base_url("");
    assert!(!JellyfinReachability::new(c).check().await);
}
