use std::sync::Arc;

use crate::model::{AccountId, Playlist, SourcedTrack, TrackRef};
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

/// Playlists kept only on this device, owned by the local account. Their items may be songs of any account.
#[derive(Clone)]
pub struct LocalPlaylists {
    store: Store,
}

impl LocalPlaylists {
    pub fn new(store: Store) -> Self {
        Self { store }
    }

    /// Returns the new playlist's id.
    pub async fn create(&self, name: &str, items: &[TrackRef]) -> Result<String, StoreError> {
        let local = self.store.local_account().await?;
        let id = new_id();
        self.store
            .create_local_playlist(local, id.clone(), name.to_owned(), items.to_vec())
            .await?;
        Ok(id)
    }

    pub async fn add(&self, playlist_id: &str, items: &[TrackRef]) -> Result<(), StoreError> {
        let local = self.store.local_account().await?;
        self.store
            .append_local_playlist_items(local, playlist_id.to_owned(), items.to_vec())
            .await
    }

    pub async fn remove(&self, playlist_id: &str, position: i32) -> Result<(), StoreError> {
        let local = self.store.local_account().await?;
        self.store
            .remove_local_playlist_item(local, playlist_id.to_owned(), position)
            .await
    }

    pub async fn rename(&self, playlist_id: &str, name: &str) -> Result<(), StoreError> {
        let local = self.store.local_account().await?;
        self.store
            .rename_local_playlist(local, playlist_id.to_owned(), name.to_owned())
            .await
    }

    pub async fn delete(&self, playlist_id: &str) -> Result<(), StoreError> {
        let local = self.store.local_account().await?;
        self.store
            .delete_local_playlist(local, playlist_id.to_owned())
            .await
    }

    /// Makes a local copy, "<name> (local)", of `from`'s playlist with `extra` appended; the source is unchanged.
    /// Returns the copy's id.
    pub async fn copy_with(
        &self,
        from: AccountId,
        playlist_id: &str,
        extra: &[TrackRef],
    ) -> Result<String, StoreError> {
        let local = self.store.local_account().await?;
        let id = new_id();
        self.store
            .copy_to_local_playlist(
                from,
                playlist_id.to_owned(),
                local,
                id.clone(),
                extra.to_vec(),
            )
            .await?;
        Ok(id)
    }

    /// One entry per position; `None` where the item's song is no longer in the library.
    pub async fn items(&self, playlist_id: &str) -> Result<Vec<Option<SourcedTrack>>, StoreError> {
        let local = self.store.local_account().await?;
        self.store
            .local_playlist_items(local, playlist_id.to_owned())
            .await
    }
}

fn new_id() -> String {
    format!("local-{}", uuid::Uuid::new_v4())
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
            .playlists_of_both(
                Some(f.account),
                f.store.local_account().await.unwrap(),
                false,
                0,
                10,
            )
            .await
            .unwrap()
            .into_iter()
            .map(|(_, summary)| summary.playlist)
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

    mod local {
        use super::*;
        use crate::model::Track;
        use crate::store::Topic;
        use crate::store::library_write::tests::track;

        struct Fixture {
            store: Store,
            jellyfin: AccountId,
            local: AccountId,
            playlists: LocalPlaylists,
        }

        impl Fixture {
            async fn new() -> Self {
                let store = Store::open_in_memory().unwrap();
                let jellyfin = add_account(&store, "user").await;
                let local = store.local_account().await.unwrap();
                store
                    .upsert_tracks(jellyfin, vec![track("j1"), track("j2")])
                    .await
                    .unwrap();
                store
                    .upsert_tracks(local, vec![track("l1"), track("l2")])
                    .await
                    .unwrap();
                Self {
                    playlists: LocalPlaylists::new(store.clone()),
                    store,
                    jellyfin,
                    local,
                }
            }

            fn j(&self, id: &str) -> TrackRef {
                TrackRef {
                    account: self.jellyfin,
                    id: id.into(),
                }
            }

            fn l(&self, id: &str) -> TrackRef {
                TrackRef {
                    account: self.local,
                    id: id.into(),
                }
            }

            fn sourced(&self, r: TrackRef) -> Option<SourcedTrack> {
                Some(SourcedTrack {
                    track: track(&r.id),
                    account: r.account,
                })
            }

            async fn item_ids(&self, playlist_id: &str) -> Vec<Option<String>> {
                self.playlists
                    .items(playlist_id)
                    .await
                    .unwrap()
                    .into_iter()
                    .map(|item| item.map(|s| s.track.id))
                    .collect()
            }
        }

        #[tokio::test]
        async fn create_keeps_songs_of_both_sources_in_order() {
            let f = Fixture::new().await;
            let changes = f.store.changes(Topic::Library);
            let before = *changes.borrow();

            let id = f
                .playlists
                .create("Mix", &[f.l("l1"), f.j("j1"), f.l("l2")])
                .await
                .unwrap();

            assert!(id.starts_with("local-"));
            assert_eq!(
                f.playlists.items(&id).await.unwrap(),
                [
                    f.sourced(f.l("l1")),
                    f.sourced(f.j("j1")),
                    f.sourced(f.l("l2"))
                ]
            );
            assert!(*changes.borrow() > before);
            let listed = f
                .store
                .playlists_of_both(None, f.local, false, 0, 10)
                .await
                .unwrap();
            assert_eq!(listed[0].1.playlist.name, "Mix");
            assert_eq!(listed[0].1.track_count, 3);
        }

        #[tokio::test]
        async fn an_item_whose_song_is_gone_reads_as_none() {
            let f = Fixture::new().await;
            let id = f
                .playlists
                .create("Mix", &[f.j("j1"), f.l("l1")])
                .await
                .unwrap();

            f.store
                .delete_library_items(f.jellyfin, LibraryKind::Tracks, vec!["j1".into()])
                .await
                .unwrap();

            assert_eq!(f.item_ids(&id).await, [None, Some("l1".into())]);
        }

        #[tokio::test]
        async fn deleting_the_jellyfin_account_keeps_its_items_as_missing() {
            let f = Fixture::new().await;
            let id = f
                .playlists
                .create("Mix", &[f.j("j1"), f.l("l1")])
                .await
                .unwrap();

            let jellyfin = f.jellyfin;
            f.store
                .call(move |c| c.execute("DELETE FROM accounts WHERE id = ?1", [jellyfin]))
                .await
                .unwrap();

            assert_eq!(f.item_ids(&id).await, [None, Some("l1".into())]);
        }

        #[tokio::test]
        async fn add_appends_and_remove_closes_the_gap() {
            let f = Fixture::new().await;
            let id = f.playlists.create("Mix", &[f.l("l1")]).await.unwrap();
            f.playlists
                .add(&id, &[f.j("j1"), f.l("l2"), f.j("j2")])
                .await
                .unwrap();

            f.playlists.remove(&id, 1).await.unwrap();

            assert_eq!(
                playlist_items(&f.store, f.local, &id).await,
                items(&[(0, "l1"), (1, "l2"), (2, "j2")])
            );
            assert_eq!(
                f.playlists.items(&id).await.unwrap()[2],
                f.sourced(f.j("j2"))
            );
        }

        #[tokio::test]
        async fn rename_and_delete() {
            let f = Fixture::new().await;
            let id = f.playlists.create("Old", &[f.l("l1")]).await.unwrap();

            f.playlists.rename(&id, "New").await.unwrap();
            let listed = f
                .store
                .playlists_of_both(None, f.local, false, 0, 10)
                .await
                .unwrap();
            assert_eq!(
                (
                    listed[0].1.playlist.name.as_str(),
                    listed[0].1.playlist.sort_name.as_str()
                ),
                ("New", "New")
            );

            f.playlists.delete(&id).await.unwrap();
            assert!(
                f.store
                    .playlists_of_both(None, f.local, false, 0, 10)
                    .await
                    .unwrap()
                    .is_empty()
            );
            assert!(playlist_items(&f.store, f.local, &id).await.is_empty());
        }

        #[tokio::test]
        async fn copy_with_keeps_the_source_order_and_appends_the_extra_songs() {
            let f = Fixture::new().await;
            f.store
                .upsert_playlists(
                    f.jellyfin,
                    vec![Playlist {
                        id: "p1".into(),
                        name: "Road trip".into(),
                        sort_name: "Road trip".into(),
                        image_tag: None,
                    }],
                )
                .await
                .unwrap();
            f.store
                .replace_playlist_items(f.jellyfin, "p1".into(), ids(&["j2", "j1"]))
                .await
                .unwrap();

            let id = f
                .playlists
                .copy_with(f.jellyfin, "p1", &[f.l("l1")])
                .await
                .unwrap();

            assert_eq!(
                f.playlists.items(&id).await.unwrap(),
                [
                    f.sourced(f.j("j2")),
                    f.sourced(f.j("j1")),
                    f.sourced(f.l("l1"))
                ]
            );
            let listed = f
                .store
                .playlists_of_both(None, f.local, false, 0, 10)
                .await
                .unwrap();
            assert_eq!(listed[0].1.playlist.name, "Road trip (local)");
            assert_eq!(
                playlist_items(&f.store, f.jellyfin, "p1").await,
                items(&[(0, "j2"), (1, "j1")])
            );
        }

        #[tokio::test]
        async fn copying_a_missing_playlist_fails_and_creates_nothing() {
            let f = Fixture::new().await;

            assert!(
                f.playlists
                    .copy_with(f.jellyfin, "none", &[])
                    .await
                    .is_err()
            );
            assert!(
                f.store
                    .playlists_of_both(None, f.local, false, 0, 10)
                    .await
                    .unwrap()
                    .is_empty()
            );
        }

        #[tokio::test]
        async fn a_jellyfin_playlist_reads_its_songs_from_its_own_account() {
            let f = Fixture::new().await;
            f.store
                .replace_playlist_items(f.jellyfin, "p1".into(), ids(&["j1"]))
                .await
                .unwrap();

            let tracks: Vec<Track> = f
                .store
                .playlist_tracks(f.jellyfin, "p1", 0, -1)
                .await
                .unwrap()
                .into_iter()
                .map(|t| t.track)
                .collect();

            assert_eq!(tracks, [track("j1")]);
        }
    }
}
