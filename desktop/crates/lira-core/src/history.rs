use std::sync::Arc;

use tokio::sync::{Mutex, watch};
use tokio::task::JoinHandle;

use crate::model::{Account, AccountId};
use crate::server::PlayHistoryServer;
use crate::store::Store;

const BATCH: u32 = 50;

/// Plays the server couldn't be told about, kept on the device until they can be sent. Failures are dropped: play
/// history must never take the app down, e.g. offline or when the account is signed out meanwhile.
#[derive(Clone)]
pub struct PlayHistory {
    store: Store,
    server: Arc<dyn PlayHistoryServer>,
    sending: Arc<Mutex<()>>,
}

impl PlayHistory {
    pub fn new(store: Store, server: Arc<dyn PlayHistoryServer>) -> Self {
        Self {
            store,
            server,
            sending: Arc::new(Mutex::new(())),
        }
    }

    pub async fn record(&self, account: AccountId, track_id: &str, played_at_ms: i64) {
        if let Err(error) = self
            .store
            .add_pending_play(account, track_id, played_at_ms)
            .await
        {
            tracing::warn!(%error, "couldn't keep a play for later");
        }
    }

    /// Sends `account`'s pending plays, oldest first, until one fails; the rest wait for the next try.
    pub async fn send(&self, account: AccountId) {
        let _sending = self.sending.lock().await;
        loop {
            let batch = match self.store.oldest_pending_plays(account, BATCH).await {
                Ok(batch) if !batch.is_empty() => batch,
                Ok(_) => return,
                Err(error) => {
                    tracing::warn!(%error, "couldn't read pending plays");
                    return;
                }
            };
            for play in batch {
                if let Err(error) = self
                    .server
                    .mark_played(&play.track_id, play.played_at)
                    .await
                {
                    tracing::info!(%error, "couldn't send a pending play; will retry");
                    return;
                }
                if let Err(error) = self.store.delete_pending_play(play.id).await {
                    tracing::warn!(%error, "couldn't forget a sent play");
                    return;
                }
            }
        }
    }
}

/// Sends the [`PlayHistory`] when the app starts online, whenever the server can be reached again, and on
/// [`PlayHistoryUploader::synced`]. Dropping it stops following the connection.
pub struct PlayHistoryUploader {
    history: PlayHistory,
    task: JoinHandle<()>,
}

impl PlayHistoryUploader {
    /// Must be called within a tokio runtime.
    pub fn spawn(
        history: PlayHistory,
        mut account: watch::Receiver<Option<Account>>,
        mut online: watch::Receiver<bool>,
    ) -> Self {
        let sender = history.clone();
        let task = tokio::spawn(async move {
            let mut last = None;
            loop {
                let signed_in = account.borrow_and_update().as_ref().map(|a| a.id);
                let target = signed_in.filter(|_| *online.borrow_and_update());
                if target != last {
                    last = target;
                    if let Some(account) = target {
                        sender.send(account).await;
                    }
                }
                let changed = tokio::select! {
                    changed = account.changed() => changed,
                    changed = online.changed() => changed,
                };
                if changed.is_err() {
                    return;
                }
            }
        });
        Self { history, task }
    }

    /// A sync of `account` just succeeded: sends its pending plays in the background.
    pub fn synced(&self, account: AccountId) {
        let history = self.history.clone();
        tokio::spawn(async move { history.send(account).await });
    }
}

impl Drop for PlayHistoryUploader {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::{AccountKind, Session};
    use crate::server::ServerError;
    use std::sync::Mutex as StdMutex;

    #[derive(Default)]
    pub(crate) struct FakePlayHistoryServer {
        pub marked: StdMutex<Vec<(String, i64)>>,
        pub fail_on: StdMutex<Option<String>>,
    }

    #[async_trait::async_trait]
    impl PlayHistoryServer for FakePlayHistoryServer {
        async fn mark_played(&self, track_id: &str, played_at_ms: i64) -> Result<(), ServerError> {
            if self.fail_on.lock().unwrap().as_deref() == Some(track_id) {
                return Err(ServerError::Unreachable);
            }
            self.marked
                .lock()
                .unwrap()
                .push((track_id.to_owned(), played_at_ms));
            Ok(())
        }
    }

    pub(crate) async fn add_account(store: &Store, user_id: &str) -> AccountId {
        let session = Session {
            server_id: "server".into(),
            server_url: "http://h".into(),
            server_name: "Home".into(),
            user_id: user_id.into(),
            user_name: user_id.into(),
        };
        store
            .upsert_account(AccountKind::Jellyfin, &session)
            .await
            .unwrap()
    }

    pub(crate) async fn pending_ids(store: &Store, account: AccountId) -> Vec<String> {
        store
            .oldest_pending_plays(account, 1_000)
            .await
            .unwrap()
            .into_iter()
            .map(|p| p.track_id)
            .collect()
    }

    struct Fixture {
        store: Store,
        account: AccountId,
        server: Arc<FakePlayHistoryServer>,
        history: PlayHistory,
    }

    impl Fixture {
        async fn new() -> Self {
            let store = Store::open_in_memory().unwrap();
            let account = add_account(&store, "user").await;
            let server = Arc::new(FakePlayHistoryServer::default());
            let history = PlayHistory::new(store.clone(), server.clone());
            Self {
                store,
                account,
                server,
                history,
            }
        }

        fn marked(&self) -> Vec<(String, i64)> {
            self.server.marked.lock().unwrap().clone()
        }
    }

    fn pairs(items: &[(&str, i64)]) -> Vec<(String, i64)> {
        items.iter().map(|(id, at)| (id.to_string(), *at)).collect()
    }

    #[tokio::test]
    async fn sends_pending_plays_oldest_first_and_forgets_them() {
        let f = Fixture::new().await;
        f.history.record(f.account, "a", 1).await;
        f.history.record(f.account, "b", 2).await;

        f.history.send(f.account).await;

        assert_eq!(f.marked(), pairs(&[("a", 1), ("b", 2)]));
        assert!(pending_ids(&f.store, f.account).await.is_empty());
    }

    #[tokio::test]
    async fn stops_at_the_first_failure_and_keeps_the_rest() {
        let f = Fixture::new().await;
        f.history.record(f.account, "a", 1).await;
        f.history.record(f.account, "b", 2).await;
        f.history.record(f.account, "c", 3).await;
        *f.server.fail_on.lock().unwrap() = Some("b".into());

        f.history.send(f.account).await;

        assert_eq!(f.marked(), pairs(&[("a", 1)]));
        assert_eq!(pending_ids(&f.store, f.account).await, ["b", "c"]);

        *f.server.fail_on.lock().unwrap() = None;
        f.history.send(f.account).await;
        assert_eq!(f.marked(), pairs(&[("a", 1), ("b", 2), ("c", 3)]));
    }

    #[tokio::test]
    async fn sends_only_the_given_accounts_plays() {
        let f = Fixture::new().await;
        let other = add_account(&f.store, "other").await;
        f.history.record(other, "x", 1).await;
        f.history.record(f.account, "a", 2).await;

        f.history.send(f.account).await;

        assert_eq!(f.marked(), pairs(&[("a", 2)]));
        assert_eq!(pending_ids(&f.store, other).await, ["x"]);
        assert!(pending_ids(&f.store, f.account).await.is_empty());
    }

    #[tokio::test]
    async fn sends_more_than_one_batch() {
        let f = Fixture::new().await;
        for i in 0..120 {
            f.history.record(f.account, &format!("t{i}"), i).await;
        }

        f.history.send(f.account).await;

        assert_eq!(f.marked().len(), 120);
        assert!(pending_ids(&f.store, f.account).await.is_empty());
    }

    mod uploader {
        use super::*;
        use std::time::Duration;

        async fn account(store: &Store, id: AccountId) -> Account {
            store.account(id).await.unwrap().unwrap()
        }

        async fn sent(f: &Fixture, count: usize) {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            while f.marked().len() < count {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "sent {:?}, expected {count} plays",
                    f.marked()
                );
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }

        #[tokio::test]
        async fn sends_at_start_when_online() {
            let f = Fixture::new().await;
            f.history.record(f.account, "a", 1).await;
            let signed_in = watch::channel(Some(account(&f.store, f.account).await)).0;
            let online = watch::channel(true).0;

            let _uploader = PlayHistoryUploader::spawn(
                f.history.clone(),
                signed_in.subscribe(),
                online.subscribe(),
            );

            sent(&f, 1).await;
            assert_eq!(f.marked(), pairs(&[("a", 1)]));
        }

        #[tokio::test]
        async fn waits_while_offline_and_sends_when_back_online() {
            let f = Fixture::new().await;
            f.history.record(f.account, "a", 1).await;
            f.history.record(f.account, "b", 2).await;
            let signed_in = watch::channel(Some(account(&f.store, f.account).await)).0;
            let online = watch::channel(false).0;
            let _uploader = PlayHistoryUploader::spawn(
                f.history.clone(),
                signed_in.subscribe(),
                online.subscribe(),
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(f.marked().is_empty());

            online.send_replace(true);

            sent(&f, 2).await;
            assert_eq!(f.marked(), pairs(&[("a", 1), ("b", 2)]));
            assert!(pending_ids(&f.store, f.account).await.is_empty());
        }

        #[tokio::test]
        async fn sends_nothing_while_signed_out() {
            let f = Fixture::new().await;
            f.history.record(f.account, "a", 1).await;
            let signed_in = watch::channel(None).0;
            let online = watch::channel(true).0;
            let _uploader = PlayHistoryUploader::spawn(
                f.history.clone(),
                signed_in.subscribe(),
                online.subscribe(),
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(f.marked().is_empty());

            signed_in.send_replace(Some(account(&f.store, f.account).await));

            sent(&f, 1).await;
        }

        #[tokio::test]
        async fn a_sync_sends_what_is_left() {
            let f = Fixture::new().await;
            let signed_in = watch::channel(Some(account(&f.store, f.account).await)).0;
            let online = watch::channel(true).0;
            let uploader = PlayHistoryUploader::spawn(
                f.history.clone(),
                signed_in.subscribe(),
                online.subscribe(),
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
            f.history.record(f.account, "a", 1).await;

            uploader.synced(f.account);

            sent(&f, 1).await;
        }
    }
}
