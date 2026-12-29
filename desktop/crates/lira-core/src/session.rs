//! The signed-in account: restoring it on start, signing in and out, and moving it to a new
//! server address.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use tokio::sync::{Mutex as AsyncMutex, watch};

use crate::model::{Account, AccountId, AccountKind, Session};
use crate::platform::SecretStore;
use crate::store::{Store, StoreError};

/// Settings key holding the id of the last signed-in account.
const ACCOUNT_KEY: &str = "account_id";
const SIGN_OUT_TIMEOUT: Duration = Duration::from_secs(5);

/// What answered at an address the user typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddressLookup {
    Found { server_id: String, url: String },
    InvalidAddress,
    NotFound,
}

/// The server calls the session needs, implemented over the real client by the app.
#[async_trait::async_trait]
pub trait SessionServer: Send + Sync {
    async fn find_server(&self, input: &str) -> AddressLookup;
    /// Ends the current server-side session; failures are ignored.
    async fn sign_out(&self);
    /// Points every later request at `base_url`, authenticated with `token`.
    fn set_session(&self, base_url: &str, token: Option<String>);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerMove {
    Moved,
    InvalidAddress,
    NotFound,
    DifferentServer,
}

#[derive(thiserror::Error, Debug)]
pub enum SessionError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("Couldn't use the secret store: {0}")]
    Secret(#[source] anyhow::Error),
}

/// Removes files an account owns outside the database; runs before its rows are deleted.
pub type SignOutHook = Arc<dyn Fn(AccountId) -> BoxFuture<'static, ()> + Send + Sync>;

/// Owns the signed-in account. A new server address is not a new account.
pub struct SessionManager {
    store: Store,
    secrets: Arc<dyn SecretStore>,
    server: Arc<dyn SessionServer>,
    account: watch::Sender<Option<Account>>,
    hooks: Mutex<Vec<SignOutHook>>,
    /// Held by every call that changes the signed-in account, so they never interleave.
    changing: AsyncMutex<()>,
}

impl SessionManager {
    pub fn new(
        store: Store,
        secrets: Arc<dyn SecretStore>,
        server: Arc<dyn SessionServer>,
    ) -> Self {
        Self {
            store,
            secrets,
            server,
            account: watch::channel(None).0,
            hooks: Mutex::new(Vec::new()),
            changing: AsyncMutex::new(()),
        }
    }

    /// The signed-in account; None while restoring and when signed out.
    pub fn account(&self) -> watch::Receiver<Option<Account>> {
        self.account.subscribe()
    }

    pub fn current(&self) -> Option<Account> {
        self.account.borrow().clone()
    }

    pub fn is_secret_fallback(&self) -> bool {
        self.secrets.is_fallback()
    }

    pub fn add_sign_out_hook(&self, hook: SignOutHook) {
        self.hooks.lock().unwrap().push(hook);
    }

    /// Signs the last account back in when its token is still stored. Without a token the
    /// account's rows are kept, so signing in again as the same user keeps its library.
    pub async fn restore(&self) -> Result<Option<Account>, SessionError> {
        let Some(id) = self.last_account_id().await? else {
            return Ok(None);
        };
        let Some(account) = self.store.account(id).await? else {
            return Ok(None);
        };
        let Some(token) = self.load_secret(id).await? else {
            return Ok(None);
        };
        self.server.set_session(&account.server_url, Some(token));
        self.account.send_replace(Some(account.clone()));
        Ok(Some(account))
    }

    /// Records a sign-in that just succeeded on the server.
    pub async fn signed_in(&self, session: &Session, token: &str) -> Result<Account, SessionError> {
        let _changing = self.changing.lock().await;
        let id = self
            .store
            .upsert_account(AccountKind::Jellyfin, session)
            .await?;
        if let Some(previous) = self.last_account_id().await?
            && previous != id
            && self.store.account(previous).await?.is_some()
        {
            self.remove_local(previous).await?;
        }
        let secrets = self.secrets.clone();
        let saved = token.to_owned();
        blocking(move || secrets.save(id, &saved)).await?;
        self.store.set_setting(ACCOUNT_KEY, &id.to_string()).await?;
        let account = Account {
            id,
            kind: AccountKind::Jellyfin,
            server_id: session.server_id.clone(),
            server_url: session.server_url.clone(),
            server_name: session.server_name.clone(),
            user_id: session.user_id.clone(),
            user_name: session.user_name.clone(),
        };
        self.server
            .set_session(&account.server_url, Some(token.to_owned()));
        self.account.send_replace(Some(account.clone()));
        Ok(account)
    }

    /// Ends the session on the server when it can be reached, and deletes the account's local
    /// data either way. The account is signed out even when removing local data fails; the
    /// error is returned afterwards.
    pub async fn sign_out(&self) -> Result<(), SessionError> {
        let _changing = self.changing.lock().await;
        let Some(account) = self.current() else {
            return Ok(());
        };
        let _ = tokio::time::timeout(SIGN_OUT_TIMEOUT, self.server.sign_out()).await;
        self.server.set_session(&account.server_url, None);
        let removed = self.remove_local(account.id).await;
        self.account.send_replace(None);
        removed
    }

    /// Moves the signed-in account to the address `input` when the same server answers there,
    /// keeping its library and downloads.
    pub async fn move_server(&self, input: &str) -> Result<ServerMove, SessionError> {
        let Some(account) = self.current() else {
            return Ok(ServerMove::NotFound);
        };
        let url = match self.server.find_server(input).await {
            AddressLookup::InvalidAddress => return Ok(ServerMove::InvalidAddress),
            AddressLookup::NotFound => return Ok(ServerMove::NotFound),
            AddressLookup::Found { server_id, .. } if server_id != account.server_id => {
                return Ok(ServerMove::DifferentServer);
            }
            AddressLookup::Found { url, .. } => url,
        };
        let _changing = self.changing.lock().await;
        let account = match self.current() {
            Some(current) if current.id == account.id => current,
            _ => return Ok(ServerMove::NotFound),
        };
        self.store.update_server_url(account.id, &url).await?;
        let token = self.load_secret(account.id).await?;
        self.server.set_session(&url, token);
        self.account.send_replace(Some(Account {
            server_url: url,
            ..account
        }));
        Ok(ServerMove::Moved)
    }

    async fn last_account_id(&self) -> Result<Option<AccountId>, SessionError> {
        Ok(self
            .store
            .get_setting(ACCOUNT_KEY)
            .await?
            .and_then(|v| v.parse().ok()))
    }

    async fn load_secret(&self, id: AccountId) -> Result<Option<String>, SessionError> {
        let secrets = self.secrets.clone();
        blocking(move || secrets.load(id)).await
    }

    /// Deletes everything the account keeps on this machine, going on past failures and
    /// returning the first. The token goes first so a failure later on cannot leave a session
    /// that `restore` would bring back.
    async fn remove_local(&self, id: AccountId) -> Result<(), SessionError> {
        let secrets = self.secrets.clone();
        let cleared = blocking(move || secrets.clear(id)).await;
        let hooks = self.hooks.lock().unwrap().clone();
        for hook in hooks {
            hook(id).await;
        }
        let deleted = async {
            self.store.delete_account(id).await?;
            self.store.delete_setting(ACCOUNT_KEY).await
        }
        .await;
        cleared.and(deleted.map_err(SessionError::from))
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, SessionError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| SessionError::Secret(e.into()))?
        .map_err(SessionError::Secret)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[derive(Default)]
    struct FakeSecrets {
        tokens: Mutex<HashMap<AccountId, String>>,
        fail_clear: AtomicBool,
    }

    impl SecretStore for FakeSecrets {
        fn load(&self, account: AccountId) -> anyhow::Result<Option<String>> {
            Ok(self.tokens.lock().unwrap().get(&account).cloned())
        }
        fn save(&self, account: AccountId, token: &str) -> anyhow::Result<()> {
            self.tokens.lock().unwrap().insert(account, token.into());
            Ok(())
        }
        fn clear(&self, account: AccountId) -> anyhow::Result<()> {
            if self.fail_clear.load(Ordering::SeqCst) {
                anyhow::bail!("keyring locked");
            }
            self.tokens.lock().unwrap().remove(&account);
            Ok(())
        }
    }

    struct FakeServer {
        lookup: Mutex<AddressLookup>,
        /// When set, `find_server` signals the first and waits on the second before answering.
        gate: Mutex<Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>>,
        sign_outs: AtomicUsize,
        session: Mutex<Option<(String, Option<String>)>>,
    }

    impl FakeServer {
        fn new() -> Self {
            Self {
                lookup: Mutex::new(AddressLookup::NotFound),
                gate: Mutex::new(None),
                sign_outs: AtomicUsize::new(0),
                session: Mutex::new(None),
            }
        }
    }

    #[async_trait::async_trait]
    impl SessionServer for FakeServer {
        async fn find_server(&self, _input: &str) -> AddressLookup {
            let gate = self.gate.lock().unwrap().clone();
            if let Some((started, release)) = gate {
                started.notify_one();
                release.notified().await;
            }
            self.lookup.lock().unwrap().clone()
        }
        async fn sign_out(&self) {
            self.sign_outs.fetch_add(1, Ordering::SeqCst);
        }
        fn set_session(&self, base_url: &str, token: Option<String>) {
            *self.session.lock().unwrap() = Some((base_url.into(), token));
        }
    }

    struct Fixture {
        store: Store,
        secrets: Arc<FakeSecrets>,
        server: Arc<FakeServer>,
        manager: SessionManager,
    }

    fn fixture() -> Fixture {
        fixture_with(
            Store::open_in_memory().unwrap(),
            Arc::new(FakeSecrets::default()),
        )
    }

    fn fixture_with(store: Store, secrets: Arc<FakeSecrets>) -> Fixture {
        let server = Arc::new(FakeServer::new());
        let manager = SessionManager::new(store.clone(), secrets.clone(), server.clone());
        Fixture {
            store,
            secrets,
            server,
            manager,
        }
    }

    fn session() -> Session {
        Session {
            server_id: "srv".into(),
            server_url: "http://old".into(),
            server_name: "Home".into(),
            user_id: "u1".into(),
            user_name: "Ann".into(),
        }
    }

    async fn track_count(store: &Store) -> i64 {
        store
            .call(|c| c.query_row("SELECT count(*) FROM tracks", [], |r| r.get(0)))
            .await
            .unwrap()
    }

    async fn add_track(store: &Store, account: AccountId) {
        store
            .call(move |c| {
                c.execute(
                    "INSERT INTO tracks (account_id, id, name, artist_names, is_favorite) VALUES (?1, 't', 'T', 'A', 0)",
                    [account],
                )
                .map(|_| ())
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn restore_with_token_emits_the_account() {
        let first = fixture();
        let account = first.manager.signed_in(&session(), "tok").await.unwrap();

        let f = fixture_with(first.store.clone(), first.secrets.clone());
        let restored = f.manager.restore().await.unwrap();

        assert_eq!(restored.as_ref(), Some(&account));
        assert_eq!(*f.manager.account().borrow(), Some(account));
        assert_eq!(
            *f.server.session.lock().unwrap(),
            Some(("http://old".into(), Some("tok".into())))
        );
    }

    #[tokio::test]
    async fn restore_without_token_signs_out_but_keeps_the_rows() {
        let first = fixture();
        let account = first.manager.signed_in(&session(), "tok").await.unwrap();
        add_track(&first.store, account.id).await;
        first.secrets.clear(account.id).unwrap();

        let f = fixture_with(first.store.clone(), first.secrets.clone());
        assert_eq!(f.manager.restore().await.unwrap(), None);
        assert_eq!(*f.manager.account().borrow(), None);
        assert!(f.store.account(account.id).await.unwrap().is_some());
        assert_eq!(track_count(&f.store).await, 1);

        let again = f.manager.signed_in(&session(), "tok2").await.unwrap();
        assert_eq!(again.id, account.id);
        assert_eq!(track_count(&f.store).await, 1);
    }

    #[tokio::test]
    async fn restore_with_nothing_saved_is_signed_out() {
        let f = fixture();
        assert_eq!(f.manager.restore().await.unwrap(), None);
    }

    #[tokio::test]
    async fn sign_out_deletes_rows_clears_secret_and_runs_hooks() {
        let f = fixture();
        let account = f.manager.signed_in(&session(), "tok").await.unwrap();
        add_track(&f.store, account.id).await;
        let hooked = Arc::new(Mutex::new(Vec::new()));
        let seen = hooked.clone();
        f.manager.add_sign_out_hook(Arc::new(move |id| {
            let seen = seen.clone();
            Box::pin(async move { seen.lock().unwrap().push(id) })
        }));

        f.manager.sign_out().await.unwrap();

        assert_eq!(f.server.sign_outs.load(Ordering::SeqCst), 1);
        assert_eq!(*hooked.lock().unwrap(), vec![account.id]);
        assert!(f.store.account(account.id).await.unwrap().is_none());
        assert_eq!(track_count(&f.store).await, 0);
        assert_eq!(f.secrets.load(account.id).unwrap(), None);
        assert_eq!(*f.manager.account().borrow(), None);
        assert_eq!(f.manager.restore().await.unwrap(), None);
    }

    #[tokio::test]
    async fn sign_out_with_a_failing_secret_store_still_signs_out_for_good() {
        let f = fixture();
        let account = f.manager.signed_in(&session(), "tok").await.unwrap();
        f.secrets.fail_clear.store(true, Ordering::SeqCst);

        let result = f.manager.sign_out().await;

        assert!(matches!(result, Err(SessionError::Secret(_))), "{result:?}");
        assert_eq!(*f.manager.account().borrow(), None);
        assert!(f.store.account(account.id).await.unwrap().is_none());
        let next_launch = fixture_with(f.store.clone(), f.secrets.clone());
        assert_eq!(next_launch.manager.restore().await.unwrap(), None);
    }

    #[tokio::test]
    async fn sign_out_with_a_failing_delete_still_signs_out_for_good() {
        let f = fixture();
        let account = f.manager.signed_in(&session(), "tok").await.unwrap();
        f.store
            .call(|c| {
                c.execute_batch(
                    "CREATE TRIGGER keep BEFORE DELETE ON accounts
                     BEGIN SELECT RAISE(ABORT, 'locked'); END;",
                )
            })
            .await
            .unwrap();

        let result = f.manager.sign_out().await;

        assert!(matches!(result, Err(SessionError::Store(_))), "{result:?}");
        assert_eq!(*f.manager.account().borrow(), None);
        assert_eq!(f.secrets.load(account.id).unwrap(), None);
        let next_launch = fixture_with(f.store.clone(), f.secrets.clone());
        assert_eq!(next_launch.manager.restore().await.unwrap(), None);
    }

    #[tokio::test]
    async fn move_finishing_after_sign_out_does_not_sign_back_in() {
        let f = fixture();
        f.manager.signed_in(&session(), "tok").await.unwrap();
        *f.server.lookup.lock().unwrap() = AddressLookup::Found {
            server_id: "srv".into(),
            url: "https://new".into(),
        };
        let lookup_started = Arc::new(tokio::sync::Notify::new());
        let release_lookup = Arc::new(tokio::sync::Notify::new());
        *f.server.gate.lock().unwrap() = Some((lookup_started.clone(), release_lookup.clone()));

        let manager = Arc::new(f.manager);
        let moving = tokio::spawn({
            let manager = manager.clone();
            async move { manager.move_server("new").await }
        });
        lookup_started.notified().await;
        manager.sign_out().await.unwrap();
        release_lookup.notify_one();

        assert_eq!(moving.await.unwrap().unwrap(), ServerMove::NotFound);
        assert_eq!(manager.current(), None);
    }

    #[tokio::test]
    async fn signing_in_as_someone_else_removes_the_stale_account() {
        let f = fixture();
        let old = f.manager.signed_in(&session(), "tok").await.unwrap();
        add_track(&f.store, old.id).await;
        f.secrets.clear(old.id).unwrap();

        let other = Session {
            user_id: "u2".into(),
            ..session()
        };
        let new = f.manager.signed_in(&other, "tok2").await.unwrap();

        assert_ne!(new.id, old.id);
        assert!(f.store.account(old.id).await.unwrap().is_none());
        assert_eq!(track_count(&f.store).await, 0);
    }

    #[tokio::test]
    async fn move_to_the_same_server_updates_the_url() {
        let f = fixture();
        let account = f.manager.signed_in(&session(), "tok").await.unwrap();
        *f.server.lookup.lock().unwrap() = AddressLookup::Found {
            server_id: "srv".into(),
            url: "https://new".into(),
        };

        assert_eq!(
            f.manager.move_server("new").await.unwrap(),
            ServerMove::Moved
        );

        let row = f.store.account(account.id).await.unwrap().unwrap();
        assert_eq!(row.server_url, "https://new");
        assert_eq!(f.manager.current().unwrap().server_url, "https://new");
        assert_eq!(
            *f.server.session.lock().unwrap(),
            Some(("https://new".into(), Some("tok".into())))
        );
    }

    #[tokio::test]
    async fn move_to_a_different_server_is_refused() {
        let f = fixture();
        let account = f.manager.signed_in(&session(), "tok").await.unwrap();
        *f.server.lookup.lock().unwrap() = AddressLookup::Found {
            server_id: "other".into(),
            url: "https://new".into(),
        };

        assert_eq!(
            f.manager.move_server("new").await.unwrap(),
            ServerMove::DifferentServer
        );
        let row = f.store.account(account.id).await.unwrap().unwrap();
        assert_eq!(row.server_url, "http://old");
    }

    #[tokio::test]
    async fn move_reports_lookup_failures() {
        let f = fixture();
        f.manager.signed_in(&session(), "tok").await.unwrap();
        for (lookup, expected) in [
            (AddressLookup::InvalidAddress, ServerMove::InvalidAddress),
            (AddressLookup::NotFound, ServerMove::NotFound),
        ] {
            *f.server.lookup.lock().unwrap() = lookup;
            assert_eq!(f.manager.move_server("x").await.unwrap(), expected);
        }
    }
}
