//! The long-lived services every screen talks to, built once at start.

use std::path::Path;
use std::sync::Arc;

use anyhow::Context;
use lira_core::session::{AddressLookup, SessionManager, SessionServer};
use lira_core::store::Store;
use lira_jellyfin::client::{DeviceInfo, JellyfinClient};
use lira_jellyfin::connect::ServerLookup;

use crate::secrets::Secrets;

/// Cheap-to-clone handle on the app's services.
#[derive(Clone)]
pub struct Services {
    #[expect(dead_code, reason = "screens that query the library read it")]
    pub store: Store,
    pub client: JellyfinClient,
    pub session: Arc<SessionManager>,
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
        Ok(Self {
            store,
            client,
            session,
        })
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
