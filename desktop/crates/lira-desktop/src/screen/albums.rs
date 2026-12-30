//! Every album, as a grid of covers.

use futures::FutureExt;
use futures::future::BoxFuture;
use iced::widget::container;
use iced::widget::image::Handle;
use iced::{Element, Fill};
use lira_core::model::{AccountId, Album};
use lira_core::store::library::ListFilter;
use lira_core::store::{Store, StoreError};

use crate::covers::CoverKey;
use crate::library::{
    self, CELL_COVER_SIZE, GRID, LibraryList, ROW_COVER_SIZE, Source, image_key, media_cell,
    media_row,
};
use crate::navigation::Page;
use crate::widget::track_row::SongStates;

pub type Message = library::Message<Album>;
pub type Screen = LibraryList<Albums>;

#[derive(Debug, Clone, Copy, Default)]
pub struct Albums {
    pub filter: ListFilter,
}

impl Source for Albums {
    type Item = Album;

    fn layout(&self) -> crate::widget::virtual_list::Layout {
        GRID
    }

    fn empty(&self) -> &'static str {
        "No albums yet."
    }

    fn count(
        &self,
        store: Store,
        account: AccountId,
    ) -> BoxFuture<'static, Result<i64, StoreError>> {
        let filter = self.filter;
        async move { store.count_albums(account, filter).await }.boxed()
    }

    fn page(
        &self,
        store: Store,
        account: AccountId,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'static, Result<Vec<Album>, StoreError>> {
        let filter = self.filter;
        async move { store.albums(account, filter, offset, limit).await }.boxed()
    }

    fn cover(&self, album: &Album) -> Option<CoverKey> {
        image_key(&album.id, album.image_tag.as_deref(), CELL_COVER_SIZE)
    }

    fn row<'a>(
        &self,
        _account: AccountId,
        _index: usize,
        album: &'a Album,
        cover: Option<&'a Handle>,
        _states: &SongStates,
    ) -> Element<'a, Message> {
        Element::from(container(cell(album, cover)).center_x(Fill)).map(Message::Open)
    }

    fn downloaded_only(&self) -> Option<bool> {
        Some(self.filter.downloaded_only)
    }

    fn set_downloaded_only(&mut self, on: bool) {
        self.filter.downloaded_only = on;
    }
}

/// An album as a cover with its name and artist below.
pub fn cell<'a>(album: &'a Album, cover: Option<&'a Handle>) -> Element<'a, Page> {
    media_cell(
        cover,
        &album.name,
        Some(subtitle(album)),
        Page::Album(album.id.clone()),
    )
}

/// `Artist · 1969`, or just the artist when the year is unknown.
pub fn subtitle(album: &Album) -> String {
    match album.year {
        Some(year) => format!("{} · {year}", album.artist_name),
        None => album.artist_name.clone(),
    }
}

/// The key of an album's cover beside a row.
pub fn row_cover_key(album: &Album) -> Option<CoverKey> {
    image_key(&album.id, album.image_tag.as_deref(), ROW_COVER_SIZE)
}

/// An album as a list row, for lists that mix kinds.
pub fn row<'a>(album: &'a Album, cover: Option<&'a Handle>) -> Element<'a, Page> {
    media_row(
        cover,
        &album.name,
        Some(subtitle(album)),
        Page::Album(album.id.clone()),
    )
}

#[cfg(test)]
pub fn test_album(id: &str, name: &str) -> Album {
    Album {
        id: id.into(),
        name: name.into(),
        sort_name: name.to_lowercase(),
        artist_name: "Artist".into(),
        year: Some(1969),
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
    fn the_subtitle_adds_the_year_when_known() {
        let mut album = test_album("a", "Abbey Road");
        assert_eq!(subtitle(&album), "Artist · 1969");
        album.year = None;
        assert_eq!(subtitle(&album), "Artist");
    }

    #[test]
    fn the_cover_is_the_albums_own_image_at_the_cell_size() {
        let mut album = test_album("a1", "Abbey Road");
        assert_eq!(
            Albums::default().cover(&album),
            Some(CoverKey::new("a1", "tag", CELL_COVER_SIZE))
        );
        album.image_tag = None;
        assert_eq!(Albums::default().cover(&album), None);
    }

    #[tokio::test]
    async fn pages_follow_the_filter() {
        let (store, account) = test_store().await;
        let mut loved = test_album("a2", "Beta");
        loved.is_favorite = true;
        store
            .upsert_albums(
                account,
                vec![(test_album("a1", "Alpha"), vec![]), (loved, vec![])],
            )
            .await
            .unwrap();

        let all = Albums::default();
        assert_eq!(all.count(store.clone(), account).await.unwrap(), 2);
        let names: Vec<_> = all
            .page(store.clone(), account, 0, 10)
            .await
            .unwrap()
            .into_iter()
            .map(|album| album.name)
            .collect();
        assert_eq!(names, ["Alpha", "Beta"]);

        let favourites = Albums {
            filter: ListFilter {
                favorites_only: true,
                ..ListFilter::default()
            },
        };
        assert_eq!(favourites.count(store.clone(), account).await.unwrap(), 1);
        let page = favourites.page(store, account, 0, 10).await.unwrap();
        assert_eq!(page[0].id, "a2");
    }
}
