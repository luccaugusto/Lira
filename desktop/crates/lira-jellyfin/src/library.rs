use crate::client::JellyfinClient;
use crate::dto::{BaseItemDto, ItemsResult};
use crate::mapping;
use lira_core::server::{LibraryKind, LibrarySource, RemoteItems, RemotePage, ServerError};
use reqwest::Method;
use std::collections::HashSet;
use std::time::UNIX_EPOCH;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

const ID_PAGE: u32 = 2000;
const FIELDS: &str = "SortName,DateCreated";

/// Reads one user's music library from a Jellyfin server.
pub struct JellyfinLibrarySource {
    client: JellyfinClient,
    user_id: String,
}

impl JellyfinLibrarySource {
    pub fn new(client: JellyfinClient, user_id: impl Into<String>) -> Self {
        Self {
            client,
            user_id: user_id.into(),
        }
    }

    async fn get(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<(ItemsResult, Option<i64>), ServerError> {
        let response = self
            .client
            .request(Method::GET, &with_query(path, query))
            .send()
            .await
            .map_err(transport_error)?;
        if !response.status().is_success() {
            return Err(ServerError::Status(response.status().as_u16()));
        }
        let server_time = response
            .headers()
            .get(reqwest::header::DATE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| httpdate::parse_http_date(value).ok())
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_millis() as i64);
        let result = response
            .json()
            .await
            .map_err(|error| ServerError::Other(error.to_string()))?;
        Ok((result, server_time))
    }

    fn items_query(&self, kind: LibraryKind) -> Vec<(&'static str, String)> {
        let mut query = vec![
            ("userId", self.user_id.clone()),
            ("includeItemTypes", item_type(kind).to_string()),
            ("recursive", "true".into()),
            ("fields", FIELDS.into()),
            ("enableUserData", "true".into()),
            ("enableImages", "true".into()),
            ("imageTypeLimit", "1".into()),
        ];
        if kind == LibraryKind::Tracks {
            query.push(("mediaTypes", "Audio".into()));
        }
        query
    }

    async fn all_ids(
        &self,
        kind: LibraryKind,
        favorites_only: bool,
    ) -> Result<HashSet<String>, ServerError> {
        let mut ids = HashSet::new();
        let mut start = 0u32;
        loop {
            let mut query = if kind == LibraryKind::Artists {
                vec![("userId", self.user_id.clone())]
            } else {
                let mut query = self.items_query(kind);
                query.retain(|(key, _)| *key != "fields");
                query
            };
            query.retain(|(key, _)| {
                !matches!(*key, "enableUserData" | "enableImages" | "imageTypeLimit")
            });
            query.push(("enableUserData", "false".into()));
            query.push(("enableImages", "false".into()));
            query.push(("sortBy", "SortName".into()));
            query.push(("startIndex", start.to_string()));
            query.push(("limit", ID_PAGE.to_string()));
            if favorites_only {
                query.push(("filters", "IsFavorite".into()));
            }
            let (page, _) = self.get(list_path(kind), &query).await?;
            let received = page.items.len() as u32;
            ids.extend(
                page.items
                    .into_iter()
                    .filter(|item| {
                        kind != LibraryKind::Playlists || mapping::is_audio_playlist(item)
                    })
                    .filter_map(|item| item.id),
            );
            start += received;
            if received == 0 || start >= page.total_record_count {
                return Ok(ids);
            }
        }
    }
}

#[async_trait::async_trait]
impl LibrarySource for JellyfinLibrarySource {
    async fn items(
        &self,
        kind: LibraryKind,
        start: u32,
        limit: u32,
        changed_since_ms: Option<i64>,
    ) -> Result<RemotePage, ServerError> {
        let mut query = if kind == LibraryKind::Artists {
            vec![
                ("userId", self.user_id.clone()),
                ("fields", FIELDS.into()),
                ("enableUserData", "true".into()),
                ("enableImages", "true".into()),
                ("imageTypeLimit", "1".into()),
            ]
        } else {
            self.items_query(kind)
        };
        query.push(("sortBy", "SortName".into()));
        query.push(("startIndex", start.to_string()));
        query.push(("limit", limit.to_string()));
        if kind != LibraryKind::Artists
            && let Some(since) = changed_since_ms
        {
            query.push(("minDateLastSaved", utc_iso(since)?));
        }
        let (page, server_time_ms) = self.get(list_path(kind), &query).await?;
        Ok(RemotePage {
            items: map_items(kind, &page.items),
            total: page.total_record_count,
            server_time_ms,
        })
    }

    async fn items_by_ids(
        &self,
        kind: LibraryKind,
        ids: &[String],
    ) -> Result<RemoteItems, ServerError> {
        if ids.is_empty() {
            return Ok(map_items(kind, &[]));
        }
        let mut query = self.items_query(kind);
        query.push(("ids", ids.join(",")));
        let (page, _) = self.get("/Items", &query).await?;
        Ok(map_items(kind, &page.items))
    }

    async fn ids(&self, kind: LibraryKind) -> Result<HashSet<String>, ServerError> {
        self.all_ids(kind, false).await
    }

    async fn favorite_ids(&self, kind: LibraryKind) -> Result<HashSet<String>, ServerError> {
        self.all_ids(kind, true).await
    }

    async fn playlist_track_ids(&self, playlist_id: &str) -> Result<Vec<String>, ServerError> {
        let path = format!("/Playlists/{playlist_id}/Items");
        let mut ids = Vec::new();
        let mut start = 0u32;
        loop {
            let query = [
                ("userId", self.user_id.clone()),
                ("startIndex", start.to_string()),
                ("limit", ID_PAGE.to_string()),
                ("enableImages", "false".into()),
                ("enableUserData", "false".into()),
            ];
            let (page, _) = self.get(&path, &query).await?;
            let received = page.items.len() as u32;
            ids.extend(
                page.items
                    .into_iter()
                    .filter(|item| item.kind.as_deref() == Some("Audio"))
                    .filter_map(|item| item.id),
            );
            start += received;
            if received == 0 || start >= page.total_record_count {
                return Ok(ids);
            }
        }
    }
}

fn item_type(kind: LibraryKind) -> &'static str {
    match kind {
        LibraryKind::Artists => "MusicArtist",
        LibraryKind::Albums => "MusicAlbum",
        LibraryKind::Tracks => "Audio",
        LibraryKind::Playlists => "Playlist",
    }
}

/// Artists are listed as album artists only; everything else comes from `/Items`.
fn list_path(kind: LibraryKind) -> &'static str {
    match kind {
        LibraryKind::Artists => "/Artists/AlbumArtists",
        _ => "/Items",
    }
}

fn map_items(kind: LibraryKind, items: &[BaseItemDto]) -> RemoteItems {
    match kind {
        LibraryKind::Artists => {
            RemoteItems::Artists(items.iter().filter_map(mapping::to_artist).collect())
        }
        LibraryKind::Albums => RemoteItems::Albums(
            items
                .iter()
                .filter_map(|item| {
                    Some((mapping::to_album(item)?, mapping::to_album_credits(item)))
                })
                .collect(),
        ),
        LibraryKind::Tracks => {
            RemoteItems::Tracks(items.iter().filter_map(mapping::to_track).collect())
        }
        LibraryKind::Playlists => RemoteItems::Playlists(
            items
                .iter()
                .filter(|item| mapping::is_audio_playlist(item))
                .filter_map(mapping::to_playlist)
                .collect(),
        ),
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

fn with_query(path: &str, query: &[(&str, String)]) -> String {
    let mut encoded = reqwest::Url::parse("http://query.invalid").expect("static URL is valid");
    encoded.query_pairs_mut().extend_pairs(query);
    format!("{path}?{}", encoded.query().unwrap_or_default())
}
