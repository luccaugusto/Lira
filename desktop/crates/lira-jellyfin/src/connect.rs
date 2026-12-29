//! Server discovery and sign-in. These are methods on [`JellyfinClient`] that take the
//! target server explicitly and never send the client's token.

use crate::client::JellyfinClient;
use crate::dto::{
    AuthenticateByName, AuthenticationResult, PublicSystemInfo, QuickConnectDto, QuickConnectResult,
};
use futures::Stream;
use lira_core::address::server_address_candidates;
use lira_core::model::{Secret, Session};
use lira_core::server::ServerReachability;
use reqwest::{Method, Response, StatusCode};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerInfo {
    pub url: String,
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerLookup {
    Found(ServerInfo),
    InvalidAddress,
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInResult {
    Success(Session, Secret),
    InvalidCredentials,
    Unreachable,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickConnectState {
    /// Waiting for the user to approve `code` from another signed-in Jellyfin client.
    Waiting(String),
    Done(SignInResult),
}

impl JellyfinClient {
    pub async fn find_server(&self, input: &str) -> ServerLookup {
        let candidates = server_address_candidates(input);
        if candidates.is_empty() {
            return ServerLookup::InvalidAddress;
        }
        self.find_server_among(&candidates).await
    }

    /// Probes `candidates` in order and returns the first that answers as a Jellyfin server.
    #[doc(hidden)]
    pub async fn find_server_among(&self, candidates: &[String]) -> ServerLookup {
        for url in candidates {
            if let Some(info) = self.probe(url).await {
                return ServerLookup::Found(info);
            }
        }
        ServerLookup::NotFound
    }

    async fn probe(&self, url: &str) -> Option<ServerInfo> {
        let response = self
            .request_to(url, Method::GET, "/System/Info/Public")
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?;
        let info: PublicSystemInfo = response.json().await.ok()?;
        let id = info.id?;
        Some(ServerInfo {
            url: url.to_string(),
            id,
            name: info.server_name.unwrap_or_else(|| url.to_string()),
        })
    }

    pub async fn quick_connect_enabled(&self, server: &ServerInfo) -> bool {
        let Ok(response) = self
            .request_to(&server.url, Method::GET, "/QuickConnect/Enabled")
            .send()
            .await
        else {
            return false;
        };
        if !response.status().is_success() {
            return false;
        }
        response.json::<bool>().await.unwrap_or(false)
    }

    pub async fn sign_in(&self, server: &ServerInfo, user: &str, password: &str) -> SignInResult {
        let sent = self
            .request_to(&server.url, Method::POST, "/Users/AuthenticateByName")
            .json(&AuthenticateByName {
                username: user,
                pw: password,
            })
            .send()
            .await;
        finish_sign_in(server, sent).await
    }

    /// Starts Quick Connect and polls until the code is approved, then signs in.
    pub fn quick_connect(
        &self,
        server: &ServerInfo,
    ) -> impl Stream<Item = QuickConnectState> + use<> {
        enum Step {
            Start,
            Poll(QuickConnectResult),
            Finished,
        }
        let client = self.clone();
        let server = server.clone();
        futures::stream::unfold(Step::Start, move |step| {
            let client = client.clone();
            let server = server.clone();
            async move {
                match step {
                    Step::Finished => None,
                    Step::Start => {
                        let sent = client
                            .request_to(&server.url, Method::POST, "/QuickConnect/Initiate")
                            .send()
                            .await;
                        match parse_json::<QuickConnectResult>(sent).await {
                            Ok(state) => Some((
                                QuickConnectState::Waiting(state.code.clone()),
                                Step::Poll(state),
                            )),
                            Err(failure) => {
                                Some((QuickConnectState::Done(*failure), Step::Finished))
                            }
                        }
                    }
                    Step::Poll(mut state) => {
                        let mut failures = 0;
                        while !state.authenticated {
                            tokio::time::sleep(client.quick_connect_interval()).await;
                            match client.poll_quick_connect(&server, &state.secret).await {
                                Poll::Next(next) => {
                                    failures = 0;
                                    state = next;
                                }
                                Poll::Retry(_) if failures + 1 < MAX_POLL_FAILURES => {
                                    failures += 1;
                                }
                                Poll::Retry(failure) | Poll::Stop(failure) => {
                                    return Some((
                                        QuickConnectState::Done(failure),
                                        Step::Finished,
                                    ));
                                }
                            }
                        }
                        let sent = client
                            .request_to(
                                &server.url,
                                Method::POST,
                                "/Users/AuthenticateWithQuickConnect",
                            )
                            .json(&QuickConnectDto {
                                secret: &state.secret,
                            })
                            .send()
                            .await;
                        let result = finish_sign_in(&server, sent).await;
                        Some((QuickConnectState::Done(result), Step::Finished))
                    }
                }
            }
        })
    }

    async fn poll_quick_connect(&self, server: &ServerInfo, secret: &Secret) -> Poll {
        let sent = self
            .request_to(
                &server.url,
                Method::GET,
                &format!("/QuickConnect/Connect?secret={}", secret.expose()),
            )
            .send()
            .await;
        let response = match sent {
            Ok(response) => response,
            Err(error) => return Poll::retry_if_unreachable(transport_failure(error)),
        };
        let status = response.status();
        if status == StatusCode::NOT_FOUND || status == StatusCode::UNAUTHORIZED {
            return Poll::Stop(SignInResult::Failed(CODE_EXPIRED.to_string()));
        }
        if status.is_server_error() {
            return Poll::Retry(status_failure(status));
        }
        if !status.is_success() {
            return Poll::Stop(status_failure(status));
        }
        match response.json().await {
            Ok(next) => Poll::Next(next),
            Err(error) => Poll::retry_if_unreachable(transport_failure(error)),
        }
    }

    /// Ends the server-side session. Failures are ignored.
    pub async fn sign_out(&self) {
        let _ = self.request(Method::POST, "/Sessions/Logout").send().await;
    }
}

const REACHABILITY_TIMEOUT: Duration = Duration::from_secs(8);

/// Checks the signed-in server through the client's current address.
#[derive(Clone)]
pub struct JellyfinReachability {
    client: JellyfinClient,
}

impl JellyfinReachability {
    pub fn new(client: JellyfinClient) -> Self {
        Self { client }
    }
}

#[async_trait::async_trait]
impl ServerReachability for JellyfinReachability {
    async fn check(&self) -> bool {
        if self.client.base_url().is_empty() {
            return false;
        }
        let sent = self
            .client
            .request(Method::GET, "/System/Info/Public")
            .send();
        match tokio::time::timeout(REACHABILITY_TIMEOUT, sent).await {
            Ok(Ok(response)) => response.status().is_success(),
            _ => false,
        }
    }
}

/// Consecutive failed Quick Connect polls after which the flow gives up.
const MAX_POLL_FAILURES: u32 = 5;
const CODE_EXPIRED: &str = "The Quick Connect code expired. Start Quick Connect again.";

enum Poll {
    Next(QuickConnectResult),
    /// A failure that may pass, such as a dropped connection or a server error.
    Retry(SignInResult),
    Stop(SignInResult),
}

impl Poll {
    fn retry_if_unreachable(failure: SignInResult) -> Self {
        if failure == SignInResult::Unreachable {
            Poll::Retry(failure)
        } else {
            Poll::Stop(failure)
        }
    }
}

fn status_failure(status: StatusCode) -> SignInResult {
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        SignInResult::InvalidCredentials
    } else {
        SignInResult::Failed(format!(
            "The server answered with HTTP {}.",
            status.as_u16()
        ))
    }
}

fn transport_failure(error: reqwest::Error) -> SignInResult {
    if error.is_connect() || error.is_timeout() || error.is_request() {
        SignInResult::Unreachable
    } else {
        SignInResult::Failed(error.to_string())
    }
}

async fn parse_json<T: serde::de::DeserializeOwned>(
    sent: Result<Response, reqwest::Error>,
) -> Result<T, Box<SignInResult>> {
    let response = sent.map_err(|e| Box::new(transport_failure(e)))?;
    if !response.status().is_success() {
        return Err(Box::new(status_failure(response.status())));
    }
    response
        .json()
        .await
        .map_err(|e| Box::new(transport_failure(e)))
}

async fn finish_sign_in(
    server: &ServerInfo,
    sent: Result<Response, reqwest::Error>,
) -> SignInResult {
    let result: AuthenticationResult = match parse_json(sent).await {
        Ok(result) => result,
        Err(failure) => return *failure,
    };
    let (Some(user), Some(token)) = (result.user, result.access_token) else {
        return SignInResult::Failed("The server did not return a session.".to_string());
    };
    let Some(user_id) = user.id else {
        return SignInResult::Failed("The server did not return a session.".to_string());
    };
    SignInResult::Success(
        Session {
            server_id: result.server_id.unwrap_or_else(|| server.id.clone()),
            server_url: server.url.clone(),
            server_name: server.name.clone(),
            user_id,
            user_name: user.name.unwrap_or_default(),
        },
        Secret::new(token),
    )
}
