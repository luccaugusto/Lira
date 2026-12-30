use std::sync::Arc;

use crate::model::AccountId;
use crate::server::{FavoriteServer, LibraryKind, ServerError};
use crate::store::{Store, StoreError};

/// What can be marked as a favourite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FavoriteKind {
    Track,
    Album,
    Artist,
}

impl FavoriteKind {
    fn library_kind(self) -> LibraryKind {
        match self {
            FavoriteKind::Track => LibraryKind::Tracks,
            FavoriteKind::Album => LibraryKind::Albums,
            FavoriteKind::Artist => LibraryKind::Artists,
        }
    }
}

/// Why a favourite mark didn't change, in words for the user.
#[derive(thiserror::Error, Debug)]
pub enum FavoriteError {
    #[error(transparent)]
    Server(#[from] ServerError),
    #[error("Changed on the server, but not on this device: {0}")]
    Store(#[from] StoreError),
    #[error("Couldn't save the favourite: {0}")]
    Local(StoreError),
}

/// Marks songs, albums and artists as favourites on the server, then on the device so the change shows before
/// the next sync. Needs the server: when it can't be reached or refuses, nothing changes on the device.
/// Favourites of the local account live on the device only and never need the server.
#[derive(Clone)]
pub struct Favorites {
    store: Store,
    server: Arc<dyn FavoriteServer>,
}

impl Favorites {
    pub fn new(store: Store, server: Arc<dyn FavoriteServer>) -> Self {
        Self { store, server }
    }

    pub async fn set(
        &self,
        account: AccountId,
        kind: FavoriteKind,
        id: &str,
        on: bool,
    ) -> Result<(), FavoriteError> {
        let local = self
            .store
            .local_account()
            .await
            .map_err(FavoriteError::Local)?;
        if account == local {
            return self
                .store
                .set_favorite(account, kind.library_kind(), id.to_owned(), on)
                .await
                .map_err(FavoriteError::Local);
        }
        self.server.set_favorite(id, on).await?;
        self.store
            .set_favorite(account, kind.library_kind(), id.to_owned(), on)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::history::tests::add_account;
    use crate::model::{Album, Artist};
    use crate::store::Topic;
    use crate::store::library_write::tests::{is_favorite, track};

    #[derive(Default)]
    struct FakeFavoriteServer {
        calls: Mutex<Vec<(String, bool)>>,
        fail: Mutex<Option<ServerError>>,
    }

    #[async_trait::async_trait]
    impl FavoriteServer for FakeFavoriteServer {
        async fn set_favorite(&self, item_id: &str, on: bool) -> Result<(), ServerError> {
            if let Some(error) = self.fail.lock().unwrap().clone() {
                return Err(error);
            }
            self.calls.lock().unwrap().push((item_id.to_owned(), on));
            Ok(())
        }
    }

    struct Fixture {
        store: Store,
        account: AccountId,
        server: Arc<FakeFavoriteServer>,
        favorites: Favorites,
    }

    impl Fixture {
        async fn new() -> Self {
            let store = Store::open_in_memory().unwrap();
            let account = add_account(&store, "user").await;
            store
                .upsert_tracks(account, vec![track("t1")])
                .await
                .unwrap();
            let server = Arc::new(FakeFavoriteServer::default());
            let favorites = Favorites::new(store.clone(), server.clone());
            Self {
                store,
                account,
                server,
                favorites,
            }
        }

        async fn track_is_favorite(&self) -> bool {
            is_favorite(&self.store, self.account, LibraryKind::Tracks, "t1").await
        }
    }

    #[tokio::test]
    async fn favourite_on_tells_the_server_then_sets_the_local_flag() {
        let f = Fixture::new().await;
        let changes = f.store.changes(Topic::Library);
        let before = *changes.borrow();

        f.favorites
            .set(f.account, FavoriteKind::Track, "t1", true)
            .await
            .unwrap();

        assert_eq!(*f.server.calls.lock().unwrap(), [("t1".to_string(), true)]);
        assert!(f.track_is_favorite().await);
        assert!(*changes.borrow() > before);
    }

    #[tokio::test]
    async fn favourite_off_clears_the_local_flag() {
        let f = Fixture::new().await;
        f.favorites
            .set(f.account, FavoriteKind::Track, "t1", true)
            .await
            .unwrap();

        f.favorites
            .set(f.account, FavoriteKind::Track, "t1", false)
            .await
            .unwrap();

        assert!(!f.track_is_favorite().await);
        assert_eq!(
            f.server.calls.lock().unwrap().last(),
            Some(&("t1".to_string(), false))
        );
    }

    #[tokio::test]
    async fn a_server_error_leaves_the_flag_unchanged_and_is_returned() {
        let f = Fixture::new().await;
        *f.server.fail.lock().unwrap() = Some(ServerError::Status(500));

        let result = f
            .favorites
            .set(f.account, FavoriteKind::Track, "t1", true)
            .await;

        assert!(matches!(
            result,
            Err(FavoriteError::Server(ServerError::Status(500)))
        ));
        assert!(!f.track_is_favorite().await);
    }

    #[tokio::test]
    async fn an_unreachable_server_reads_as_such() {
        let f = Fixture::new().await;
        *f.server.fail.lock().unwrap() = Some(ServerError::Unreachable);

        let error = f
            .favorites
            .set(f.account, FavoriteKind::Track, "t1", true)
            .await
            .unwrap_err();

        assert_eq!(error.to_string(), "Couldn't reach the server.");
    }

    #[tokio::test]
    async fn albums_and_artists_are_marked_in_their_own_tables() {
        let f = Fixture::new().await;
        let album = Album {
            id: "a1".into(),
            name: "Album".into(),
            sort_name: "album".into(),
            artist_name: "Artist".into(),
            year: None,
            image_tag: None,
            is_favorite: false,
            date_created: None,
        };
        let artist = Artist {
            id: "r1".into(),
            name: "Artist".into(),
            sort_name: "artist".into(),
            image_tag: None,
            is_favorite: false,
        };
        f.store
            .upsert_albums(f.account, vec![(album, Vec::new())])
            .await
            .unwrap();
        f.store
            .upsert_artists(f.account, vec![artist])
            .await
            .unwrap();

        f.favorites
            .set(f.account, FavoriteKind::Album, "a1", true)
            .await
            .unwrap();
        f.favorites
            .set(f.account, FavoriteKind::Artist, "r1", true)
            .await
            .unwrap();

        assert!(is_favorite(&f.store, f.account, LibraryKind::Albums, "a1").await);
        assert!(is_favorite(&f.store, f.account, LibraryKind::Artists, "r1").await);
        assert!(!f.track_is_favorite().await);
    }

    #[tokio::test]
    async fn a_local_favourite_is_saved_on_the_device_only() {
        let f = Fixture::new().await;
        *f.server.fail.lock().unwrap() = Some(ServerError::Unreachable);
        let local = f.store.local_account().await.unwrap();
        f.store
            .upsert_tracks(local, vec![track("l1")])
            .await
            .unwrap();

        f.favorites
            .set(local, FavoriteKind::Track, "l1", true)
            .await
            .unwrap();

        assert!(is_favorite(&f.store, local, LibraryKind::Tracks, "l1").await);
        assert!(f.server.calls.lock().unwrap().is_empty());
        assert!(!f.track_is_favorite().await);
    }
}
