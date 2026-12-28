//! Jellyfin-backed pieces the app plugs into the core's traits.

use std::collections::HashSet;
use std::sync::{Arc, RwLock};

use anyhow::Context;
use lira_core::model::AccountId;
use lira_core::server::{LibraryKind, LibrarySource, RemoteItems, RemotePage, ServerError};
use lira_core::sync::syncing_account;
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
        let response = request.send().await?;
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok());
        check_cover_response(response.status(), content_type)?;
        Ok(response.bytes().await?.to_vec())
    }
}

/// Only a 200 with an image is a cover; anything else (such as a proxy's login page) must not
/// be cached as one.
fn check_cover_response(
    status: reqwest::StatusCode,
    content_type: Option<&str>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        status == reqwest::StatusCode::OK,
        "cover request failed: {status}"
    );
    anyhow::ensure!(
        content_type.is_some_and(|value| value.starts_with("image/")),
        "cover response is not an image: {}",
        content_type.unwrap_or("no content type")
    );
    Ok(())
}

/// The library source of whoever is signed in, so one sync runner serves every sign-in.
/// Calls fail unless they come from a sync of the account the source belongs to.
#[derive(Default)]
pub struct SignedInSource {
    current: RwLock<Option<(AccountId, Arc<JellyfinLibrarySource>)>>,
}

impl SignedInSource {
    pub fn set(&self, source: Option<(AccountId, JellyfinLibrarySource)>) {
        *self.current.write().unwrap() =
            source.map(|(account, source)| (account, Arc::new(source)));
    }

    fn current(&self) -> Result<Arc<JellyfinLibrarySource>, ServerError> {
        let current = self.current.read().unwrap().clone();
        match current {
            Some((account, source)) if syncing_account() == Some(account) => Ok(source),
            Some(_) => Err(ServerError::Other("Signed in to another account.".into())),
            None => Err(ServerError::Other("Not signed in.".into())),
        }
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

    fn library_source() -> JellyfinLibrarySource {
        let device = lira_jellyfin::client::DeviceInfo {
            name: "box".into(),
            id: "dev".into(),
            version: "0".into(),
        };
        // Nothing listens on the discard port, so a call that gets through is unreachable.
        let client = JellyfinClient::new("http://127.0.0.1:9", device, Some("tok".into()));
        JellyfinLibrarySource::new(client, "user")
    }

    #[tokio::test]
    async fn only_a_sync_of_the_sources_account_reaches_the_server() {
        use lira_core::sync::{LibrarySync, SyncStatus};
        let (store, account) = crate::library::test_store().await;
        let source = Arc::new(SignedInSource::default());
        source.set(Some((account, library_source())));
        let sync = LibrarySync::new(store, source, Arc::new(lira_core::clock::SystemClock));
        let failure = |sync: &LibrarySync| match &*sync.status().borrow() {
            SyncStatus::Failed(error) => error.clone(),
            other => panic!("expected a failure, got {other:?}"),
        };

        assert!(!sync.sync(account + 1).await);
        assert_eq!(failure(&sync), "Signed in to another account.");
        assert!(!sync.sync(account).await);
        assert_ne!(failure(&sync), "Signed in to another account.");
    }

    #[test]
    fn only_a_200_image_is_a_cover() {
        use reqwest::StatusCode;
        assert!(check_cover_response(StatusCode::OK, Some("image/jpeg")).is_ok());
        assert!(check_cover_response(StatusCode::OK, Some("text/html; charset=utf-8")).is_err());
        assert!(check_cover_response(StatusCode::OK, None).is_err());
        assert!(
            check_cover_response(StatusCode::NON_AUTHORITATIVE_INFORMATION, Some("image/png"))
                .is_err()
        );
        assert!(check_cover_response(StatusCode::NOT_FOUND, Some("image/png")).is_err());
    }

    #[tokio::test]
    async fn signed_out_the_source_fails_instead_of_reaching_the_server() {
        let source = SignedInSource::default();
        assert!(matches!(
            source.ids(LibraryKind::Albums).await,
            Err(ServerError::Other(_))
        ));
    }
}
