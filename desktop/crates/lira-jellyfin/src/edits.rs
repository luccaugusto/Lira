use crate::client::JellyfinClient;
use lira_core::server::{FavoriteServer, PlaylistServer, ServerError};
use reqwest::{Method, RequestBuilder, Response};
use serde::Deserialize;
use serde_json::json;

/// Songs added per request: their ids travel in the URL, whose length servers and proxies cap.
const ADD_BATCH: usize = 100;

/// Changes one user's favourites and playlists on a Jellyfin server. Item ids are sent exactly as the server gave
/// them.
pub struct JellyfinEdits {
    client: JellyfinClient,
    user_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PlaylistCreated {
    id: String,
}

impl JellyfinEdits {
    pub fn new(client: JellyfinClient, user_id: impl Into<String>) -> Self {
        Self {
            client,
            user_id: user_id.into(),
        }
    }

    async fn send(&self, request: RequestBuilder) -> Result<Response, ServerError> {
        let response = request.send().await.map_err(transport_error)?;
        if !response.status().is_success() {
            return Err(ServerError::Status(response.status().as_u16()));
        }
        Ok(response)
    }
}

#[async_trait::async_trait]
impl FavoriteServer for JellyfinEdits {
    async fn set_favorite(&self, item_id: &str, on: bool) -> Result<(), ServerError> {
        let method = if on { Method::POST } else { Method::DELETE };
        let path = with_query(
            &format!("/UserFavoriteItems/{item_id}"),
            &[("userId", self.user_id.clone())],
        );
        self.send(self.client.request(method, &path)).await?;
        Ok(())
    }
}

#[async_trait::async_trait]
impl PlaylistServer for JellyfinEdits {
    async fn create(&self, name: &str, track_ids: &[String]) -> Result<String, ServerError> {
        let body = json!({
            "Name": name,
            "Ids": track_ids,
            "UserId": self.user_id,
            "MediaType": "Audio",
        });
        let response = self
            .send(self.client.request(Method::POST, "/Playlists").json(&body))
            .await?;
        let created: PlaylistCreated = response
            .json()
            .await
            .map_err(|error| ServerError::Other(error.to_string()))?;
        Ok(created.id)
    }

    async fn add(&self, playlist_id: &str, track_ids: &[String]) -> Result<(), ServerError> {
        for batch in track_ids.chunks(ADD_BATCH) {
            let path = with_query(
                &format!("/Playlists/{playlist_id}/Items"),
                &[("ids", batch.join(",")), ("userId", self.user_id.clone())],
            );
            self.send(self.client.request(Method::POST, &path)).await?;
        }
        Ok(())
    }
}

fn transport_error(error: reqwest::Error) -> ServerError {
    if error.is_connect() || error.is_timeout() || error.is_request() {
        ServerError::Unreachable
    } else {
        ServerError::Other(error.to_string())
    }
}

fn with_query(path: &str, query: &[(&str, String)]) -> String {
    let mut encoded = reqwest::Url::parse("http://query.invalid").expect("static URL is valid");
    encoded.query_pairs_mut().extend_pairs(query);
    format!("{path}?{}", encoded.query().unwrap_or_default())
}
