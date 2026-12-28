use tokio::sync::watch;

use crate::model::AccountId;

pub trait NetworkMonitor: Send + Sync {
    fn connected(&self) -> watch::Receiver<bool>;
    /// None when unknown; Wi-Fi-only downloads then run.
    fn on_wifi(&self) -> watch::Receiver<Option<bool>>;
}

/// Keeps access tokens outside the database, one per account. Calls may block.
pub trait SecretStore: Send + Sync {
    fn load(&self, account: AccountId) -> anyhow::Result<Option<String>>;
    fn save(&self, account: AccountId, token: &str) -> anyhow::Result<()>;
    fn clear(&self, account: AccountId) -> anyhow::Result<()>;
    /// Whether tokens are kept in a plain file because no keyring was found.
    fn is_fallback(&self) -> bool {
        false
    }
}
