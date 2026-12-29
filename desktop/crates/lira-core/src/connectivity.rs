use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::model::Account;
use crate::platform::NetworkMonitor;
use crate::server::ServerReachability;
use crate::sync::SyncStatus;

const FIRST_RETRY: Duration = Duration::from_secs(15);
const MAX_RETRY: Duration = Duration::from_secs(2 * 60);

/// How long to wait before each check while the server can't be reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryWaits {
    pub first: Duration,
    pub max: Duration,
}

impl Default for RetryWaits {
    fn default() -> Self {
        Self {
            first: FIRST_RETRY,
            max: MAX_RETRY,
        }
    }
}

impl RetryWaits {
    /// The waits in order: `first`, doubling up to `max`, then `max` for ever.
    pub fn iter(self) -> impl Iterator<Item = Duration> {
        std::iter::successors(Some(self.first.min(self.max)), move |wait| {
            Some((*wait * 2).min(self.max))
        })
    }
}

/// Whether the signed-in account's server can be used right now. Offline means no network, or a server that didn't
/// answer the last check; until a check says otherwise the server counts as reachable.
///
/// The server is checked when the network comes back, when a sync fails and on [`Connectivity::recheck`], and again
/// with growing waits while it can't be reached. Dropping it stops all of that.
pub struct Connectivity {
    shared: Arc<Shared>,
    online: watch::Receiver<bool>,
    task: JoinHandle<()>,
}

struct Shared {
    connected: watch::Receiver<bool>,
    reachability: Arc<dyn ServerReachability>,
    /// The last check's answer; a check under way keeps the previous one, so the UI doesn't flicker.
    server_up: watch::Sender<bool>,
    /// Bumped when the answer is known without a check; checks started before then are ignored.
    epoch: AtomicU64,
}

impl Shared {
    async fn check(&self) -> bool {
        let epoch = self.epoch.load(Ordering::SeqCst);
        let up = self.reachability.check().await;
        if self.epoch.load(Ordering::SeqCst) == epoch {
            self.server_up.send_if_modified(|current| {
                let changed = *current != up;
                *current = up;
                changed
            });
        }
        up
    }

    fn set_up_without_check(&self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        self.server_up
            .send_if_modified(|current| !std::mem::replace(current, true));
    }

    fn check_in_background(self: &Arc<Self>) {
        let shared = self.clone();
        tokio::spawn(async move {
            shared.check().await;
        });
    }
}

impl Connectivity {
    /// Must be called within a tokio runtime.
    pub fn spawn(
        network: &dyn NetworkMonitor,
        reachability: Arc<dyn ServerReachability>,
        account: watch::Receiver<Option<Account>>,
        sync_status: watch::Receiver<SyncStatus>,
    ) -> Self {
        Self::spawn_with(
            network,
            reachability,
            account,
            sync_status,
            RetryWaits::default(),
        )
    }

    pub fn spawn_with(
        network: &dyn NetworkMonitor,
        reachability: Arc<dyn ServerReachability>,
        account: watch::Receiver<Option<Account>>,
        sync_status: watch::Receiver<SyncStatus>,
        waits: RetryWaits,
    ) -> Self {
        let connected = network.connected();
        let (online_tx, online) = watch::channel(*connected.borrow());
        let shared = Arc::new(Shared {
            connected: connected.clone(),
            reachability,
            server_up: watch::channel(true).0,
            epoch: AtomicU64::new(0),
        });
        let task = tokio::spawn(follow(
            shared.clone(),
            connected,
            account,
            sync_status,
            online_tx,
            waits,
        ));
        Self {
            shared,
            online,
            task,
        }
    }

    /// Network connected and the server not known to be down.
    pub fn online(&self) -> watch::Receiver<bool> {
        self.online.clone()
    }

    /// Checks the server again in the background, e.g. after a request to it failed.
    pub fn recheck(&self) {
        self.shared.check_in_background();
    }

    /// Checks the server now and returns whether the app is online.
    pub async fn check_now(&self) -> bool {
        let connected = *self.shared.connected.borrow();
        connected && self.shared.check().await
    }

    /// A request to the server just succeeded.
    pub fn mark_reachable(&self) {
        self.shared.set_up_without_check();
    }
}

impl Drop for Connectivity {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn follow(
    shared: Arc<Shared>,
    mut connected: watch::Receiver<bool>,
    mut account: watch::Receiver<Option<Account>>,
    mut sync_status: watch::Receiver<SyncStatus>,
    online: watch::Sender<bool>,
    waits: RetryWaits,
) {
    let mut server_up = shared.server_up.subscribe();
    let mut open = Open {
        connected: true,
        account: true,
        sync: true,
    };
    let mut was_active = false;
    let mut retry: Option<JoinHandle<()>> = None;
    loop {
        let signed_in = account.borrow_and_update().is_some();
        let is_connected = *connected.borrow_and_update();
        let active = signed_in && is_connected;
        if !signed_in {
            // A new account starts with an unknown, so reachable, server.
            shared.set_up_without_check();
        }
        if active && !was_active {
            shared.check_in_background();
        }
        was_active = active;

        let up = *server_up.borrow_and_update();
        let down = active && !up;
        if down && retry.is_none() {
            retry = Some(tokio::spawn(retry_while_down(shared.clone(), waits)));
        } else if !down && let Some(task) = retry.take() {
            task.abort();
        }
        online.send_if_modified(|current| {
            let next = is_connected && up;
            let changed = *current != next;
            *current = next;
            changed
        });

        tokio::select! {
            changed = connected.changed(), if open.connected => open.connected = changed.is_ok(),
            changed = account.changed(), if open.account => open.account = changed.is_ok(),
            changed = server_up.changed() => {
                if changed.is_err() {
                    break;
                }
            }
            changed = sync_status.changed(), if open.sync => match changed {
                Ok(()) => {
                    let status = sync_status.borrow_and_update().clone();
                    if matches!(status, SyncStatus::Failed(_)) {
                        shared.check_in_background();
                    }
                }
                Err(_) => open.sync = false,
            },
            () = online.closed() => break,
        }
    }
    if let Some(task) = retry {
        task.abort();
    }
}

struct Open {
    connected: bool,
    account: bool,
    sync: bool,
}

/// Checks the server with growing waits; aborted once it answers or the network goes away.
async fn retry_while_down(shared: Arc<Shared>, waits: RetryWaits) {
    for wait in waits.iter() {
        tokio::time::sleep(wait).await;
        shared.check().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AccountKind;
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    struct FakeNetwork {
        connected: watch::Sender<bool>,
        on_wifi: watch::Sender<Option<bool>>,
    }

    impl FakeNetwork {
        fn new(connected: bool) -> Self {
            Self {
                connected: watch::channel(connected).0,
                on_wifi: watch::channel(None).0,
            }
        }
    }

    impl NetworkMonitor for FakeNetwork {
        fn connected(&self) -> watch::Receiver<bool> {
            self.connected.subscribe()
        }

        fn on_wifi(&self) -> watch::Receiver<Option<bool>> {
            self.on_wifi.subscribe()
        }
    }

    #[derive(Default)]
    struct FakeReachability {
        down: AtomicBool,
        checks: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl ServerReachability for FakeReachability {
        async fn check(&self) -> bool {
            self.checks.fetch_add(1, Ordering::SeqCst);
            !self.down.load(Ordering::SeqCst)
        }
    }

    fn account() -> Account {
        Account {
            id: 1,
            kind: AccountKind::Jellyfin,
            server_id: "server".into(),
            server_url: "http://h".into(),
            server_name: "Home".into(),
            user_id: "user".into(),
            user_name: "user".into(),
        }
    }

    /// Retries long enough apart that a test sees exactly the checks it caused, unless it asks for fast retries.
    const SLOW: RetryWaits = RetryWaits {
        first: Duration::from_secs(60),
        max: Duration::from_secs(60),
    };

    struct Fixture {
        network: FakeNetwork,
        reachability: Arc<FakeReachability>,
        account: watch::Sender<Option<Account>>,
        sync: watch::Sender<SyncStatus>,
        connectivity: Connectivity,
    }

    impl Fixture {
        fn new(connected: bool, server_down: bool, waits: RetryWaits) -> Self {
            let network = FakeNetwork::new(connected);
            let reachability = Arc::new(FakeReachability::default());
            reachability.down.store(server_down, Ordering::SeqCst);
            let account = watch::channel(Some(account())).0;
            let sync = watch::channel(SyncStatus::Idle).0;
            let connectivity = Connectivity::spawn_with(
                &network,
                reachability.clone(),
                account.subscribe(),
                sync.subscribe(),
                waits,
            );
            Self {
                network,
                reachability,
                account,
                sync,
                connectivity,
            }
        }

        fn set_server_down(&self, down: bool) {
            self.reachability.down.store(down, Ordering::SeqCst);
        }

        fn checks(&self) -> usize {
            self.reachability.checks.load(Ordering::SeqCst)
        }

        async fn becomes(&self, online: bool) {
            let mut rx = self.connectivity.online();
            let waited =
                tokio::time::timeout(Duration::from_secs(2), rx.wait_for(|v| *v == online)).await;
            assert!(
                waited.is_ok_and(|r| r.is_ok()),
                "online never became {online}"
            );
        }

        async fn checked(&self, times: usize) {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            while self.checks() < times {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "checked {} times, expected {times}",
                    self.checks()
                );
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }

    #[test]
    fn retries_wait_15_seconds_doubling_up_to_2_minutes() {
        let waits: Vec<u64> = RetryWaits::default()
            .iter()
            .take(6)
            .map(|w| w.as_secs())
            .collect();
        assert_eq!(waits, [15, 30, 60, 120, 120, 120]);
    }

    #[tokio::test]
    async fn starts_online_and_checks_the_server_when_signed_in_and_connected() {
        let f = Fixture::new(true, false, SLOW);
        assert!(*f.connectivity.online().borrow());
        f.checked(1).await;
        f.becomes(true).await;
    }

    #[tokio::test]
    async fn server_down_is_offline() {
        let f = Fixture::new(true, true, SLOW);
        f.becomes(false).await;
    }

    #[tokio::test]
    async fn network_down_is_offline() {
        let f = Fixture::new(true, false, SLOW);
        f.checked(1).await;
        f.network.connected.send_replace(false);
        f.becomes(false).await;
    }

    #[tokio::test]
    async fn a_recheck_that_succeeds_is_online_again() {
        let f = Fixture::new(true, true, SLOW);
        f.becomes(false).await;

        f.set_server_down(false);
        f.connectivity.recheck();

        f.becomes(true).await;
    }

    #[tokio::test]
    async fn check_now_answers_and_updates_the_state() {
        let f = Fixture::new(true, false, SLOW);
        f.checked(1).await;
        f.set_server_down(true);
        assert!(!f.connectivity.check_now().await);
        f.becomes(false).await;

        f.network.connected.send_replace(false);
        f.set_server_down(false);
        assert!(!f.connectivity.check_now().await);
    }

    #[tokio::test]
    async fn the_network_coming_back_checks_the_server() {
        let f = Fixture::new(false, true, SLOW);
        assert!(!*f.connectivity.online().borrow());
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(f.checks(), 0);

        f.network.connected.send_replace(true);

        f.checked(1).await;
        f.becomes(false).await;
    }

    #[tokio::test]
    async fn nobody_signed_in_checks_nothing() {
        let f = Fixture::new(true, true, SLOW);
        f.checked(1).await;
        f.becomes(false).await;

        f.account.send_replace(None);

        f.becomes(true).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(f.checks(), 1);
    }

    #[tokio::test]
    async fn a_failed_sync_checks_the_server() {
        let f = Fixture::new(true, false, SLOW);
        f.checked(1).await;
        f.set_server_down(true);

        f.sync
            .send_replace(SyncStatus::Failed("Couldn't reach the server.".into()));

        f.checked(2).await;
        f.becomes(false).await;
    }

    #[tokio::test]
    async fn a_successful_request_marks_the_server_reachable() {
        let f = Fixture::new(true, true, SLOW);
        f.becomes(false).await;

        f.connectivity.mark_reachable();

        f.becomes(true).await;
    }

    #[tokio::test]
    async fn an_unreachable_server_is_checked_again_until_it_answers() {
        let fast = RetryWaits {
            first: Duration::from_millis(10),
            max: Duration::from_millis(40),
        };
        let f = Fixture::new(true, true, fast);
        f.becomes(false).await;
        f.checked(3).await;

        f.set_server_down(false);

        f.becomes(true).await;
        let after = f.checks();
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(f.checks(), after, "kept retrying after the server answered");
    }

    #[tokio::test]
    async fn retries_stop_while_the_network_is_down() {
        let fast = RetryWaits {
            first: Duration::from_millis(10),
            max: Duration::from_millis(10),
        };
        let f = Fixture::new(true, true, fast);
        f.becomes(false).await;

        f.network.connected.send_replace(false);
        tokio::time::sleep(Duration::from_millis(30)).await;
        let after = f.checks();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(f.checks(), after, "kept retrying without a network");
    }
}
