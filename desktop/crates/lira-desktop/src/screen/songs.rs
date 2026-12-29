//! Every song, as a list.

use futures::FutureExt;
use futures::future::BoxFuture;
use iced::Element;
use iced::widget::image::Handle;
use lira_core::model::{AccountId, Track};
use lira_core::store::library::ListFilter;
use lira_core::store::{Store, StoreError};

use crate::covers::CoverKey;
use crate::library::{self, LIST, LibraryList, Source};
use crate::navigation::Page;
use crate::widget::track_row::{self, track_row};

pub type Message = library::Message<Track>;
pub type Screen = LibraryList<Songs>;

#[derive(Debug, Clone, Copy, Default)]
pub struct Songs {
    pub filter: ListFilter,
}

impl Source for Songs {
    type Item = Track;

    fn layout(&self) -> crate::widget::virtual_list::Layout {
        LIST
    }

    fn empty(&self) -> &'static str {
        "No songs yet."
    }

    fn count(
        &self,
        store: Store,
        account: AccountId,
    ) -> BoxFuture<'static, Result<i64, StoreError>> {
        let filter = self.filter;
        async move { store.count_tracks(account, filter).await }.boxed()
    }

    fn page(
        &self,
        store: Store,
        account: AccountId,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'static, Result<Vec<Track>, StoreError>> {
        let filter = self.filter;
        async move { store.tracks(account, filter, offset, limit).await }.boxed()
    }

    fn cover(&self, track: &Track) -> Option<CoverKey> {
        track_row::cover_key(track)
    }

    fn row<'a>(&self, track: &'a Track, cover: Option<&'a Handle>) -> Element<'a, Page> {
        track_row(track, true, None).cover(cover).into()
    }
}

#[cfg(test)]
pub fn test_track(id: &str, name: &str) -> Track {
    Track {
        id: id.into(),
        name: name.into(),
        album_id: Some("a1".into()),
        album_name: Some("Album".into()),
        artist_names: "Artist".into(),
        disc_number: Some(1),
        track_number: Some(1),
        duration_ms: Some(60_000),
        image_item_id: Some("a1".into()),
        image_tag: Some("tag".into()),
        is_favorite: false,
        date_created: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::test_store;

    #[test]
    fn a_song_uses_its_own_cover() {
        assert_eq!(
            Songs::default().cover(&test_track("t1", "Song")),
            Some(CoverKey::new("a1", "tag", track_row::COVER_SIZE))
        );
    }

    #[tokio::test]
    async fn pages_are_cut_at_the_offset_and_limit() {
        let (store, account) = test_store().await;
        store
            .upsert_tracks(
                account,
                vec![
                    test_track("t3", "C"),
                    test_track("t1", "A"),
                    test_track("t2", "B"),
                ],
            )
            .await
            .unwrap();
        let source = Songs::default();
        assert_eq!(source.count(store.clone(), account).await.unwrap(), 3);
        let page = source.page(store, account, 1, 1).await.unwrap();
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].id, "t2");
    }
}
