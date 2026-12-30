//! Every artist, as a list.

use futures::FutureExt;
use futures::future::BoxFuture;
use iced::Element;
use iced::widget::image::Handle;
use lira_core::model::{AccountId, Artist};
use lira_core::store::library::ListFilter;
use lira_core::store::{Store, StoreError};

use crate::covers::CoverKey;
use crate::library::{self, LIST, LibraryList, ROW_COVER_SIZE, Source, image_key, media_row};
use crate::navigation::Page;
use crate::widget::track_row::SongStates;

pub type Message = library::Message<Artist>;
pub type Screen = LibraryList<Artists>;

#[derive(Debug, Clone, Copy, Default)]
pub struct Artists {
    pub filter: ListFilter,
}

impl Source for Artists {
    type Item = Artist;

    fn layout(&self) -> crate::widget::virtual_list::Layout {
        LIST
    }

    fn empty(&self) -> &'static str {
        "No artists yet."
    }

    fn count(
        &self,
        store: Store,
        account: AccountId,
    ) -> BoxFuture<'static, Result<i64, StoreError>> {
        let filter = self.filter;
        async move { store.count_artists(account, filter).await }.boxed()
    }

    fn page(
        &self,
        store: Store,
        account: AccountId,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'static, Result<Vec<Artist>, StoreError>> {
        let filter = self.filter;
        async move { store.artists(account, filter, offset, limit).await }.boxed()
    }

    fn cover(&self, artist: &Artist) -> Option<CoverKey> {
        cover_key(artist)
    }

    fn row<'a>(
        &self,
        _account: AccountId,
        _index: usize,
        artist: &'a Artist,
        cover: Option<&'a Handle>,
        _states: &SongStates,
    ) -> Element<'a, Message> {
        row(artist, cover).map(Message::Open)
    }

    fn downloaded_only(&self) -> Option<bool> {
        Some(self.filter.downloaded_only)
    }

    fn set_downloaded_only(&mut self, on: bool) {
        self.filter.downloaded_only = on;
    }
}

pub fn cover_key(artist: &Artist) -> Option<CoverKey> {
    image_key(&artist.id, artist.image_tag.as_deref(), ROW_COVER_SIZE)
}

pub fn row<'a>(artist: &'a Artist, cover: Option<&'a Handle>) -> Element<'a, Page> {
    media_row(cover, &artist.name, None, Page::Artist(artist.id.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::test_store;

    fn artist(id: &str, name: &str, tag: Option<&str>) -> Artist {
        Artist {
            id: id.into(),
            name: name.into(),
            sort_name: name.to_lowercase(),
            image_tag: tag.map(Into::into),
            is_favorite: false,
        }
    }

    #[test]
    fn an_artist_has_a_cover_only_with_an_image_tag() {
        assert_eq!(
            cover_key(&artist("r1", "Radiohead", Some("t"))),
            Some(CoverKey::new("r1", "t", ROW_COVER_SIZE))
        );
        assert_eq!(cover_key(&artist("r1", "Radiohead", None)), None);
    }

    #[tokio::test]
    async fn pages_come_in_sort_order() {
        let (store, account) = test_store().await;
        store
            .upsert_artists(
                account,
                vec![artist("b", "Beck", None), artist("a", "ABBA", None)],
            )
            .await
            .unwrap();
        let credit = |album: &str, artist: &str| lira_core::model::AlbumCredit {
            album_id: album.into(),
            artist_id: artist.into(),
            position: 0,
        };
        store
            .upsert_albums(
                account,
                vec![
                    (
                        crate::screen::albums::test_album("al1", "One"),
                        vec![credit("al1", "a")],
                    ),
                    (
                        crate::screen::albums::test_album("al2", "Two"),
                        vec![credit("al2", "b")],
                    ),
                ],
            )
            .await
            .unwrap();
        let source = Artists::default();
        assert_eq!(source.count(store.clone(), account).await.unwrap(), 2);
        let names: Vec<_> = source
            .page(store, account, 0, 10)
            .await
            .unwrap()
            .into_iter()
            .map(|artist| artist.name)
            .collect();
        assert_eq!(names, ["ABBA", "Beck"]);
    }
}
