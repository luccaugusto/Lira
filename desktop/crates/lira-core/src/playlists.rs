use std::sync::Arc;

use crate::model::{AccountId, Playlist};
use crate::server::{PlaylistServer, ServerError};
use crate::store::{Store, StoreError};

/// Why the server didn't make a playlist change, in words for the user.
#[derive(thiserror::Error, Debug)]
pub enum PlaylistEditError {
    #[error("You can't change this playlist.")]
    NotAllowed,
    #[error(transparent)]
    Server(ServerError),
    #[error("Changed on the server, but not on this device: {0}")]
    Store(#[from] StoreError),
}

impl From<ServerError> for PlaylistEditError {
    fn from(error: ServerError) -> Self {
        match error {
            ServerError::Status(401 | 403) => PlaylistEditError::NotAllowed,
            other => PlaylistEditError::Server(other),
        }
    }
}

/// Creates playlists and adds songs to them on the server, then mirrors the change on the device so it shows
/// before the next sync. Needs the server: nothing changes on the device when it can't be reached or refuses.
#[derive(Clone)]
pub struct PlaylistEditor {
    server: Arc<dyn PlaylistServer>,
    store: Store,
}

impl PlaylistEditor {
    pub fn new(server: Arc<dyn PlaylistServer>, store: Store) -> Self {
        Self { server, store }
    }

    /// Returns the new playlist's id.
    pub async fn create(
        &self,
        account: AccountId,
        name: &str,
        track_ids: &[String],
    ) -> Result<String, PlaylistEditError> {
        let id = self.server.create(name, track_ids).await?;
        let playlist = Playlist {
            id: id.clone(),
            name: name.to_owned(),
            sort_name: name.to_owned(),
            image_tag: None,
        };
        self.store.upsert_playlists(account, vec![playlist]).await?;
        self.store
            .append_playlist_items(account, id.clone(), track_ids.to_vec())
            .await?;
        Ok(id)
    }

    pub async fn add(
        &self,
        account: AccountId,
        playlist_id: &str,
        track_ids: &[String],
    ) -> Result<(), PlaylistEditError> {
        self.server.add(playlist_id, track_ids).await?;
        self.store
            .append_playlist_items(account, playlist_id.to_owned(), track_ids.to_vec())
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::history::tests::add_account;
    use crate::server::LibraryKind;
    use crate::store::library_write::tests::playlist_items;

    #[derive(Default)]
    struct FakePlaylistServer {
        created: Mutex<Vec<(String, Vec<String>)>>,
        added: Mutex<Vec<(String, Vec<String>)>>,
        fail: Mutex<Option<ServerError>>,
    }

    impl FakePlaylistServer {
        fn check(&self) -> Result<(), ServerError> {
            match self.fail.lock().unwrap().clone() {
                Some(error) => Err(error),
                None => Ok(()),
            }
        }
    }

    #[async_trait::async_trait]
    impl PlaylistServer for FakePlaylistServer {
        async fn create(&self, name: &str, track_ids: &[String]) -> Result<String, ServerError> {
            self.check()?;
            self.created
                .lock()
                .unwrap()
                .push((name.to_owned(), track_ids.to_vec()));
            Ok("new-playlist".into())
        }

        async fn add(&self, playlist_id: &str, track_ids: &[String]) -> Result<(), ServerError> {
            self.check()?;
            self.added
                .lock()
                .unwrap()
                .push((playlist_id.to_owned(), track_ids.to_vec()));
            Ok(())
        }
    }

    struct Fixture {
        store: Store,
        account: AccountId,
        server: Arc<FakePlaylistServer>,
        editor: PlaylistEditor,
    }

    impl Fixture {
        async fn new() -> Self {
            let store = Store::open_in_memory().unwrap();
            let account = add_account(&store, "user").await;
            let server = Arc::new(FakePlaylistServer::default());
            let editor = PlaylistEditor::new(server.clone(), store.clone());
            Self {
                store,
                account,
                server,
                editor,
            }
        }

        async fn items(&self, playlist_id: &str) -> Vec<(i64, String)> {
            playlist_items(&self.store, self.account, playlist_id).await
        }
    }

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    fn items(pairs: &[(i64, &str)]) -> Vec<(i64, String)> {
        pairs.iter().map(|(p, id)| (*p, id.to_string())).collect()
    }

    #[tokio::test]
    async fn create_stores_the_playlist_and_its_songs_locally() {
        let f = Fixture::new().await;

        let id = f
            .editor
            .create(f.account, "Road trip", &ids(&["t1", "t2"]))
            .await
            .unwrap();

        assert_eq!(id, "new-playlist");
        assert_eq!(
            *f.server.created.lock().unwrap(),
            [("Road trip".to_string(), ids(&["t1", "t2"]))]
        );
        let stored = f
            .store
            .playlists(f.account, false, 0, 10)
            .await
            .unwrap()
            .into_iter()
            .map(|summary| summary.playlist)
            .collect::<Vec<_>>();
        assert_eq!(
            stored,
            [Playlist {
                id: "new-playlist".into(),
                name: "Road trip".into(),
                sort_name: "Road trip".into(),
                image_tag: None,
            }]
        );
        assert_eq!(f.items(&id).await, items(&[(0, "t1"), (1, "t2")]));
    }

    #[tokio::test]
    async fn an_empty_playlist_can_be_created() {
        let f = Fixture::new().await;

        let id = f.editor.create(f.account, "Later", &[]).await.unwrap();

        assert_eq!(
            f.store
                .library_ids(f.account, LibraryKind::Playlists)
                .await
                .unwrap(),
            std::slice::from_ref(&id)
        );
        assert!(f.items(&id).await.is_empty());
    }

    #[tokio::test]
    async fn add_appends_after_the_songs_already_there() {
        let f = Fixture::new().await;
        f.store
            .replace_playlist_items(f.account, "p1".into(), ids(&["a", "b"]))
            .await
            .unwrap();

        f.editor
            .add(f.account, "p1", &ids(&["c", "a"]))
            .await
            .unwrap();

        assert_eq!(
            *f.server.added.lock().unwrap(),
            [("p1".to_string(), ids(&["c", "a"]))]
        );
        assert_eq!(
            f.items("p1").await,
            items(&[(0, "a"), (1, "b"), (2, "c"), (3, "a")])
        );
    }

    #[tokio::test]
    async fn a_server_error_changes_nothing_locally() {
        let f = Fixture::new().await;
        f.store
            .replace_playlist_items(f.account, "p1".into(), ids(&["a"]))
            .await
            .unwrap();
        *f.server.fail.lock().unwrap() = Some(ServerError::Unreachable);

        let added = f.editor.add(f.account, "p1", &ids(&["b"])).await;
        let created = f.editor.create(f.account, "New", &ids(&["b"])).await;

        assert!(matches!(
            added,
            Err(PlaylistEditError::Server(ServerError::Unreachable))
        ));
        assert_eq!(
            created.unwrap_err().to_string(),
            "Couldn't reach the server."
        );
        assert_eq!(f.items("p1").await, items(&[(0, "a")]));
        assert!(
            f.store
                .library_ids(f.account, LibraryKind::Playlists)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_refusal_says_the_playlist_cant_be_changed() {
        let f = Fixture::new().await;
        for status in [401, 403] {
            *f.server.fail.lock().unwrap() = Some(ServerError::Status(status));
            let error = f
                .editor
                .add(f.account, "p1", &ids(&["a"]))
                .await
                .unwrap_err();
            assert!(matches!(error, PlaylistEditError::NotAllowed));
            assert_eq!(error.to_string(), "You can't change this playlist.");
        }
        *f.server.fail.lock().unwrap() = Some(ServerError::Status(500));
        let error = f
            .editor
            .add(f.account, "p1", &ids(&["a"]))
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "The server answered with HTTP 500.");
    }
}
