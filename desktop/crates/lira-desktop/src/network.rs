//! Network state from NetworkManager over D-Bus. Without NetworkManager the network counts as
//! connected and Wi-Fi as unknown, so the server check alone decides whether the app is online.

use std::sync::Arc;

use futures::StreamExt;
use lira_core::platform::NetworkMonitor;
use tokio::sync::watch;

/// `NM_CONNECTIVITY_FULL`: the host can reach the internet.
const CONNECTIVITY_FULL: u32 = 4;
const WIFI_CONNECTION_TYPE: &str = "802-11-wireless";

#[zbus::proxy(
    interface = "org.freedesktop.NetworkManager",
    default_service = "org.freedesktop.NetworkManager",
    default_path = "/org/freedesktop/NetworkManager"
)]
trait NetworkManager {
    #[zbus(property)]
    fn connectivity(&self) -> zbus::Result<u32>;

    #[zbus(property)]
    fn primary_connection_type(&self) -> zbus::Result<String>;
}

pub struct NetworkManagerMonitor {
    connected: Arc<watch::Sender<bool>>,
    on_wifi: Arc<watch::Sender<Option<bool>>>,
}

impl NetworkManagerMonitor {
    /// Reads the current state, then follows NetworkManager's changes in the background. Must be
    /// called within a tokio runtime.
    pub async fn start() -> Self {
        let monitor = Self {
            connected: Arc::new(watch::channel(true).0),
            on_wifi: Arc::new(watch::channel(None).0),
        };
        match proxy().await {
            Ok(proxy) => {
                if read(&proxy, &monitor.connected, &monitor.on_wifi).await {
                    tokio::spawn(follow(
                        proxy,
                        monitor.connected.clone(),
                        monitor.on_wifi.clone(),
                    ));
                }
            }
            Err(error) => tracing::info!("no NetworkManager, assuming a network: {error}"),
        }
        monitor
    }
}

impl NetworkMonitor for NetworkManagerMonitor {
    fn connected(&self) -> watch::Receiver<bool> {
        self.connected.subscribe()
    }

    fn on_wifi(&self) -> watch::Receiver<Option<bool>> {
        self.on_wifi.subscribe()
    }
}

async fn proxy() -> zbus::Result<NetworkManagerProxy<'static>> {
    let connection = zbus::Connection::system().await?;
    NetworkManagerProxy::new(&connection).await
}

/// Sets both values from NetworkManager; false when it doesn't answer.
async fn read(
    proxy: &NetworkManagerProxy<'_>,
    connected: &watch::Sender<bool>,
    on_wifi: &watch::Sender<Option<bool>>,
) -> bool {
    let connectivity = match proxy.connectivity().await {
        Ok(value) => value,
        Err(error) => {
            tracing::info!("NetworkManager doesn't answer, assuming a network: {error}");
            return false;
        }
    };
    connected.send_replace(is_connected(connectivity));
    if let Ok(kind) = proxy.primary_connection_type().await {
        on_wifi.send_replace(wifi(&kind));
    }
    true
}

async fn follow(
    proxy: NetworkManagerProxy<'static>,
    connected: Arc<watch::Sender<bool>>,
    on_wifi: Arc<watch::Sender<Option<bool>>>,
) {
    let mut connectivity = proxy.receive_connectivity_changed().await;
    let mut kind = proxy.receive_primary_connection_type_changed().await;
    loop {
        tokio::select! {
            Some(change) = connectivity.next() => {
                if let Ok(value) = change.get().await {
                    set(&connected, is_connected(value));
                }
            }
            Some(change) = kind.next() => {
                if let Ok(value) = change.get().await {
                    set(&on_wifi, wifi(&value));
                }
            }
            else => return,
        }
    }
}

fn set<T: PartialEq>(sender: &watch::Sender<T>, value: T) {
    sender.send_if_modified(|current| {
        let changed = *current != value;
        if changed {
            *current = value;
        }
        changed
    });
}

fn is_connected(connectivity: u32) -> bool {
    connectivity == CONNECTIVITY_FULL
}

/// `None` without a primary connection.
fn wifi(connection_type: &str) -> Option<bool> {
    (!connection_type.is_empty()).then(|| connection_type == WIFI_CONNECTION_TYPE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_full_connectivity_is_connected() {
        assert!(is_connected(4));
        for value in [0, 1, 2, 3] {
            assert!(!is_connected(value), "{value} counted as connected");
        }
    }

    #[test]
    fn the_primary_connection_type_tells_wifi() {
        assert_eq!(wifi("802-11-wireless"), Some(true));
        assert_eq!(wifi("802-3-ethernet"), Some(false));
        assert_eq!(wifi(""), None);
    }

    #[test]
    fn unchanged_values_wake_nobody() {
        let (tx, rx) = watch::channel(true);
        set(&tx, true);
        assert!(!rx.has_changed().unwrap());
        set(&tx, false);
        assert!(rx.has_changed().unwrap());
    }
}
