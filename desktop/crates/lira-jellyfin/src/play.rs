use crate::client::JellyfinClient;
use lira_core::model::PlayReport;
use lira_core::server::{PlayHistoryServer, PlayReportServer, ServerError};
use reqwest::{Method, StatusCode};
use serde_json::json;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

const TICKS_PER_MS: i64 = 10_000;

/// Tells Jellyfin what this device plays and what was played while it couldn't be reached.
pub struct JellyfinPlayServer {
    client: JellyfinClient,
    user_id: String,
}

impl JellyfinPlayServer {
    pub fn new(client: JellyfinClient, user_id: impl Into<String>) -> Self {
        Self {
            client,
            user_id: user_id.into(),
        }
    }

    async fn post(
        &self,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<StatusCode, ServerError> {
        let mut request = self.client.request(Method::POST, path);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.map_err(transport_error)?;
        Ok(response.status())
    }
}

#[async_trait::async_trait]
impl PlayReportServer for JellyfinPlayServer {
    async fn send(&self, report: &PlayReport) -> Result<(), ServerError> {
        let ticks = report.position_ms() * TICKS_PER_MS;
        let (path, body) = match report {
            PlayReport::Started {
                track_id,
                is_paused,
                ..
            } => ("/Sessions/Playing", playing(track_id, ticks, *is_paused)),
            PlayReport::Progress {
                track_id,
                is_paused,
                ..
            } => (
                "/Sessions/Playing/Progress",
                playing(track_id, ticks, *is_paused),
            ),
            PlayReport::Stopped { track_id, .. } => (
                "/Sessions/Playing/Stopped",
                json!({ "ItemId": track_id, "PositionTicks": ticks, "Failed": false }),
            ),
        };
        let status = self.post(path, Some(body)).await?;
        if !status.is_success() {
            return Err(ServerError::Status(status.as_u16()));
        }
        Ok(())
    }
}

fn playing(track_id: &str, ticks: i64, is_paused: bool) -> serde_json::Value {
    json!({
        "ItemId": track_id,
        "PositionTicks": ticks,
        "IsPaused": is_paused,
        "CanSeek": true,
        "IsMuted": false,
        "PlayMethod": "DirectPlay",
        "RepeatMode": "RepeatNone",
        "PlaybackOrder": "Default",
    })
}

#[async_trait::async_trait]
impl PlayHistoryServer for JellyfinPlayServer {
    async fn mark_played(&self, track_id: &str, played_at_ms: i64) -> Result<(), ServerError> {
        // Given a date, Jellyfin also adds one to the play count.
        let date = utc_iso(played_at_ms)?;
        let mut url = reqwest::Url::parse("http://query.invalid").expect("static URL is valid");
        url.query_pairs_mut()
            .append_pair("userId", &self.user_id)
            .append_pair("datePlayed", &date);
        let path = format!(
            "/UserPlayedItems/{track_id}?{}",
            url.query().unwrap_or_default()
        );
        let status = self.post(&path, None).await?;
        // A song deleted from the server has nothing left to count.
        if status.is_success() || status == StatusCode::NOT_FOUND {
            Ok(())
        } else {
            Err(ServerError::Status(status.as_u16()))
        }
    }
}

fn utc_iso(ms: i64) -> Result<String, ServerError> {
    OffsetDateTime::UNIX_EPOCH
        .checked_add(time::Duration::milliseconds(ms))
        .ok_or_else(|| ServerError::Other(format!("Timestamp {ms} is out of range.")))?
        .format(&Rfc3339)
        .map_err(|error| ServerError::Other(error.to_string()))
}

fn transport_error(error: reqwest::Error) -> ServerError {
    if error.is_connect() || error.is_timeout() || error.is_request() {
        ServerError::Unreachable
    } else {
        ServerError::Other(error.to_string())
    }
}
