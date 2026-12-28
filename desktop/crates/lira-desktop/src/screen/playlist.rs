//! One playlist's songs, in order.

use futures::FutureExt;
use futures::future::BoxFuture;
use iced::Element;
use iced::widget::image::Handle;
use iced::widget::{column, text};
use lira_core::model::AccountId;
use lira_core::store::library::PlaylistTrack;
use lira_core::store::{Store, StoreError};

use crate::covers::CoverKey;
use crate::library::{self, LIST, LibraryList, Source, count_label, muted};
use crate::navigation::Page;
use crate::widget::track_row::{self, track_row};

pub type Message = library::Message<PlaylistTrack>;

#[derive(Debug, Clone)]
pub struct PlaylistTracks {
    pub id: String,
}

impl Source for PlaylistTracks {
    type Item = PlaylistTrack;

    fn layout(&self) -> crate::widget::virtual_list::Layout {
        LIST
    }

    fn empty(&self) -> &'static str {
        "This playlist is empty."
    }

    fn count(
        &self,
        store: Store,
        account: AccountId,
    ) -> BoxFuture<'static, Result<i64, StoreError>> {
        let id = self.id.clone();
        async move { store.count_playlist_tracks(account, &id).await }.boxed()
    }

    fn page(
        &self,
        store: Store,
        account: AccountId,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'static, Result<Vec<PlaylistTrack>, StoreError>> {
        let id = self.id.clone();
        async move { store.playlist_tracks(account, &id, offset, limit).await }.boxed()
    }

    fn cover(&self, item: &PlaylistTrack) -> Option<CoverKey> {
        track_row::cover_key(&item.track)
    }

    fn row<'a>(&self, item: &'a PlaylistTrack, cover: Option<&'a Handle>) -> Element<'a, Page> {
        track_row(&item.track, true, None).cover(cover).into()
    }
}

pub struct PlaylistPage {
    name: String,
    pub list: LibraryList<PlaylistTracks>,
}

impl PlaylistPage {
    pub fn new(id: String, name: String, account: AccountId, key: u64) -> Self {
        Self {
            name,
            list: LibraryList::new(PlaylistTracks { id }, account, key),
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let count = self
            .list
            .total()
            .map(|total| count_label(total as i64, "song", "songs"))
            .unwrap_or_default();
        column![
            column![text(&self.name).size(24), text(count).style(muted)]
                .spacing(4)
                .padding(16),
            self.list.view(),
        ]
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::test_store;
    use crate::screen::songs::test_track;

    #[tokio::test]
    async fn a_song_listed_twice_shows_twice_in_playlist_order() {
        let (store, account) = test_store().await;
        store
            .upsert_albums(
                account,
                vec![(crate::screen::albums::test_album("a1", "Album"), vec![])],
            )
            .await
            .unwrap();
        store
            .upsert_tracks(
                account,
                vec![test_track("t1", "One"), test_track("t2", "Two")],
            )
            .await
            .unwrap();
        store
            .upsert_playlists(
                account,
                vec![crate::screen::playlists::test_summary("p1", "Mix", 0, None).playlist],
            )
            .await
            .unwrap();
        store
            .replace_playlist_items(
                account,
                "p1".into(),
                vec!["t2".into(), "t1".into(), "t2".into()],
            )
            .await
            .unwrap();

        let source = PlaylistTracks { id: "p1".into() };
        assert_eq!(source.count(store.clone(), account).await.unwrap(), 3);
        let ids: Vec<_> = source
            .page(store, account, 0, 10)
            .await
            .unwrap()
            .into_iter()
            .map(|item| item.track.id)
            .collect();
        assert_eq!(ids, ["t2", "t1", "t2"]);
    }
}
