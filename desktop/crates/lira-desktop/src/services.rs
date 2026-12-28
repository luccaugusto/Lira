//! The long-lived services every screen talks to, built once at start.

use std::path::Path;
use std::sync::Arc;

use anyhow::Context;
use lira_core::clock::SystemClock;
use lira_core::model::Account;
use lira_core::session::{AddressLookup, SessionManager, SessionServer};
use lira_core::store::Store;
use lira_core::sync::{DEFAULT_SYNC_PERIOD, LibrarySync, SyncRunner};
use lira_jellyfin::client::{DeviceInfo, JellyfinClient};
use lira_jellyfin::connect::ServerLookup;
use lira_jellyfin::library::JellyfinLibrarySource;

use crate::covers::CoverCache;
use crate::jellyfin::{JellyfinCovers, SignedInSource};
use crate::secrets::Secrets;

/// Cheap-to-clone handle on the app's services.
#[derive(Clone)]
pub struct Services {
    pub store: Store,
    pub session: Arc<SessionManager>,
    pub covers: CoverCache,
    pub sync: Arc<SyncRunner>,
    library_source: Arc<SignedInSource>,
    pub client: JellyfinClient,
}

impl Services {
    /// Opens the database in `data_dir` and wires the services; nobody is signed in yet.
    pub async fn open(data_dir: &Path, secrets: Secrets) -> anyhow::Result<Self> {
        let store = Store::open(data_dir.join("lira.db")).context("opening the database")?;
        let device = DeviceInfo {
            name: hostname(),
            id: store.device_id().await?,
            version: env!("CARGO_PKG_VERSION").to_string(),
        };
        let client = JellyfinClient::new("", device, None);
        let session = Arc::new(SessionManager::new(
            store.clone(),
            Arc::new(secrets),
            Arc::new(JellyfinSession(client.clone())),
        ));
        let covers_dir = CoverCache::default_dir().unwrap_or_else(|| data_dir.join("covers"));
        let covers = CoverCache::new(
            covers_dir,
            Arc::new(JellyfinCovers::new(client.clone())),
            None,
        );

        let library_source = Arc::new(SignedInSource::default());
        let sync = Arc::new(SyncRunner::new(
            Arc::new(LibrarySync::new(
                store.clone(),
                library_source.clone(),
                Arc::new(SystemClock),
            )),
            DEFAULT_SYNC_PERIOD,
        ));
        {
            let (sync, source) = (sync.clone(), library_source.clone());
            session.add_sign_out_hook(Arc::new(move |_| {
                let (sync, source) = (sync.clone(), source.clone());
                Box::pin(async move {
                    sync.stop();
                    source.set(None);
                })
            }));
        }
        Ok(Self {
            store,
            session,
            covers,
            sync,
            library_source,
            client,
        })
    }

    /// Syncs `account`'s library now and then periodically. Needs a tokio runtime.
    pub fn start_sync(&self, account: &Account) {
        self.library_source.set(Some((
            account.id,
            JellyfinLibrarySource::new(self.client.clone(), account.user_id.clone()),
        )));
        self.sync.start(account.id);
    }

    /// Syncs the signed-in account's library unless a requested sync is still running. Needs a
    /// tokio runtime.
    pub fn request_sync(&self) {
        if let Some(account) = self.session.current() {
            self.sync.request(account.id);
        }
    }
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Linux".to_string())
}

struct JellyfinSession(JellyfinClient);

#[async_trait::async_trait]
impl SessionServer for JellyfinSession {
    async fn find_server(&self, input: &str) -> AddressLookup {
        match self.0.find_server(input).await {
            ServerLookup::Found(info) => AddressLookup::Found {
                server_id: info.id,
                url: info.url,
            },
            ServerLookup::InvalidAddress => AddressLookup::InvalidAddress,
            ServerLookup::NotFound => AddressLookup::NotFound,
        }
    }

    async fn sign_out(&self) {
        self.0.sign_out().await;
    }

    fn set_session(&self, base_url: &str, token: Option<String>) {
        self.0.set_base_url(base_url);
        self.0.set_token(token);
    }
}
