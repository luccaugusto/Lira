//! Jellyfin-backed pieces the app plugs into the core's traits.

use std::collections::HashSet;
use std::sync::{Arc, RwLock};

use anyhow::Context;
use lira_core::server::{LibraryKind, LibrarySource, RemoteItems, RemotePage, ServerError};
use lira_jellyfin::client::JellyfinClient;
use lira_jellyfin::library::JellyfinLibrarySource;

use crate::covers::{CoverKey, CoverSource};

/// Fetches covers from the signed-in server.
pub struct JellyfinCovers {
    client: JellyfinClient,
    http: reqwest::Client,
}

impl JellyfinCovers {
    pub fn new(client: JellyfinClient) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .expect("HTTP client configuration is valid");
        Self { client, http }
    }
}

#[async_trait::async_trait]
impl CoverSource for JellyfinCovers {
    async fn fetch(&self, key: &CoverKey) -> anyhow::Result<Vec<u8>> {
        let url = self
            .client
            .cover_url(&key.item_id, &key.tag, key.size)
            .context("signed out")?;
        let mut request = self.http.get(url);
        for (name, value) in self.client.auth_headers() {
            request = request.header(name, value);
        }
        let response = request.send().await?.error_for_status()?;
        Ok(response.bytes().await?.to_vec())
    }
}

/// The library source of whoever is signed in, so one sync runner serves every sign-in.
#[derive(Default)]
pub struct SignedInSource {
    current: RwLock<Option<Arc<JellyfinLibrarySource>>>,
}

impl SignedInSource {
    pub fn set(&self, source: Option<JellyfinLibrarySource>) {
        *self.current.write().unwrap() = source.map(Arc::new);
    }

    fn current(&self) -> Result<Arc<JellyfinLibrarySource>, ServerError> {
        self.current
            .read()
            .unwrap()
            .clone()
            .ok_or_else(|| ServerError::Other("Not signed in.".into()))
    }
}

#[async_trait::async_trait]
impl LibrarySource for SignedInSource {
    async fn items(
        &self,
        kind: LibraryKind,
        start: u32,
        limit: u32,
        changed_since_ms: Option<i64>,
    ) -> Result<RemotePage, ServerError> {
        self.current()?
            .items(kind, start, limit, changed_since_ms)
            .await
    }

    async fn items_by_ids(
        &self,
        kind: LibraryKind,
        ids: &[String],
    ) -> Result<RemoteItems, ServerError> {
        self.current()?.items_by_ids(kind, ids).await
    }

    async fn ids(&self, kind: LibraryKind) -> Result<HashSet<String>, ServerError> {
        self.current()?.ids(kind).await
    }

    async fn favorite_ids(&self, kind: LibraryKind) -> Result<HashSet<String>, ServerError> {
        self.current()?.favorite_ids(kind).await
    }

    async fn playlist_track_ids(&self, playlist_id: &str) -> Result<Vec<String>, ServerError> {
        self.current()?.playlist_track_ids(playlist_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn signed_out_the_source_fails_instead_of_reaching_the_server() {
        let source = SignedInSource::default();
        assert!(matches!(
            source.ids(LibraryKind::Albums).await,
            Err(ServerError::Other(_))
        ));
    }
}
