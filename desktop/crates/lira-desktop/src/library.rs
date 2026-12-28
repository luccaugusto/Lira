//! What the library screens share: a paged list of one kind of item that follows the
//! database, and the rows and cells that show albums, artists and playlists.
//!
//! A screen with a paged list owns a [`LibraryList`] over a [`Source`]. The list re-counts and
//! reloads its pages whenever the `Library` topic changes (its subscription emits once on
//! start, which is also how it first loads) and loads covers for the items in view.

use std::fmt::Debug;

use futures::future::BoxFuture;
use iced::widget::image::Handle;
use iced::widget::{button, center, column, container, text};
use iced::{Element, Fill, Subscription, Task, Theme};
use lira_core::model::AccountId;
use lira_core::store::{Store, StoreError, Topic};

use crate::app::watch;
use crate::covers::{CoverCache, CoverKey};
use crate::navigation::Page;
use crate::services::Services;
use crate::widget::cover::{self, Covers, cover};
use crate::widget::track_row::{self, COVER_SIZE};
use crate::widget::virtual_list::{Layout, LoadPage, Pages, Viewport, virtual_list};

/// Width of a cover in a grid cell or shelf.
pub const CELL_COVER: f32 = 150.0;
/// Pixel size covers are fetched at for cells: twice the shown size.
pub const CELL_COVER_SIZE: u32 = 2 * CELL_COVER as u32;
/// Height of a cell: the cover and two lines of text.
const CELL_HEIGHT: f32 = CELL_COVER + 52.0;

pub const GRID: Layout = Layout::Grid {
    min_cell_width: CELL_COVER,
    cell_height: CELL_HEIGHT,
    spacing: 16.0,
};
pub const LIST: Layout = Layout::List {
    row_height: track_row::HEIGHT,
};

/// One kind of item in a [`LibraryList`], and the queries and rows that go with it.
pub trait Source: Clone + Send + Sync + 'static {
    type Item: Clone + Debug + Send + 'static;

    fn layout(&self) -> Layout;
    /// Shown when the list has no items.
    fn empty(&self) -> &'static str;
    fn count(
        &self,
        store: Store,
        account: AccountId,
    ) -> BoxFuture<'static, Result<i64, StoreError>>;
    fn page(
        &self,
        store: Store,
        account: AccountId,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'static, Result<Vec<Self::Item>, StoreError>>;
    fn cover(&self, item: &Self::Item) -> Option<CoverKey>;
    fn row<'a>(&self, item: &'a Self::Item, cover: Option<&'a Handle>) -> Element<'a, Page>;
}

#[derive(Debug, Clone)]
pub enum Message<T> {
    /// The library changed.
    Changed,
    /// The count asked for by the `Changed` numbered `.0`.
    Counted(u64, Result<usize, String>),
    Page(LoadPage, Result<Vec<T>, String>),
    Scrolled(Viewport),
    Cover(cover::Loaded),
    /// A row asked for a page; the app handles it.
    Open(Page),
}

pub struct LibraryList<S: Source> {
    source: S,
    account: AccountId,
    /// Tells this list's subscription apart from another list of the same account.
    key: u64,
    pages: Pages<S::Item>,
    covers: Covers,
    /// Numbers the latest count query; answers to older ones are dropped.
    query: u64,
    total: Option<usize>,
    error: Option<String>,
}

impl<S: Source> LibraryList<S> {
    pub fn new(source: S, account: AccountId, key: u64) -> Self {
        Self {
            pages: Pages::new(source.layout()),
            source,
            account,
            key,
            covers: Covers::default(),
            query: 0,
            total: None,
            error: None,
        }
    }

    pub fn update(
        &mut self,
        message: Message<S::Item>,
        services: &Services,
    ) -> Task<Message<S::Item>> {
        self.apply(message, &services.store, &services.covers)
    }

    fn apply(
        &mut self,
        message: Message<S::Item>,
        store: &Store,
        covers: &CoverCache,
    ) -> Task<Message<S::Item>> {
        match message {
            Message::Changed => {
                self.query += 1;
                let query = self.query;
                Task::perform(
                    self.source.count(store.clone(), self.account),
                    move |result| {
                        Message::Counted(
                            query,
                            result
                                .map(|count| count.max(0) as usize)
                                .map_err(|e| e.to_string()),
                        )
                    },
                )
            }
            Message::Counted(query, _) if query != self.query => Task::none(),
            Message::Counted(_, Ok(total)) => {
                self.total = Some(total);
                self.error = None;
                let loads = self.pages.reset(total);
                Task::batch([self.load(loads, store), self.show_covers(covers)])
            }
            Message::Counted(_, Err(error)) => {
                self.error = Some(error);
                Task::none()
            }
            Message::Page(load, Ok(items)) => {
                self.pages.loaded(load, items);
                self.show_covers(covers)
            }
            Message::Page(load, Err(error)) => {
                self.pages.failed(load);
                self.error = Some(error);
                Task::none()
            }
            Message::Scrolled(viewport) => {
                let loads = self.pages.scrolled(viewport);
                Task::batch([self.load(loads, store), self.show_covers(covers)])
            }
            Message::Cover(loaded) => {
                self.covers.loaded(loaded);
                Task::none()
            }
            Message::Open(_) => Task::none(),
        }
    }

    fn load(&self, loads: Vec<LoadPage>, store: &Store) -> Task<Message<S::Item>> {
        Task::batch(loads.into_iter().map(|load| {
            Task::perform(
                self.source
                    .page(store.clone(), self.account, load.offset(), load.limit()),
                move |result| Message::Page(load, result.map_err(|e| e.to_string())),
            )
        }))
    }

    fn show_covers(&mut self, covers: &CoverCache) -> Task<Message<S::Item>> {
        let keys: Vec<CoverKey> = self
            .pages
            .visible_items()
            .filter_map(|item| self.source.cover(item))
            .collect();
        self.covers.show(keys, covers).map(Message::Cover)
    }

    /// The number of items, once counted.
    pub fn total(&self) -> Option<usize> {
        self.total
    }

    pub fn view(&self) -> Element<'_, Message<S::Item>> {
        if self.total == Some(0) && self.error.is_none() {
            return center(text(self.source.empty())).into();
        }
        let list = virtual_list(
            &self.pages,
            |_, item| {
                let handle = self
                    .source
                    .cover(item)
                    .and_then(|key| self.covers.get(&key));
                self.source.row(item, handle).map(Message::Open)
            },
            Message::Scrolled,
        );
        match &self.error {
            Some(error) => column![
                text(error).style(text::danger),
                container(list).width(Fill).height(Fill)
            ]
            .spacing(8)
            .into(),
            None => list.into(),
        }
    }

    pub fn subscription(&self, services: &Services) -> Subscription<Message<S::Item>> {
        watch(
            ("library", self.account, self.key),
            services.store.changes(Topic::Library),
        )
        .map(|_| Message::Changed)
    }
}

/// A cover key for an item's own image.
pub fn image_key(item_id: &str, tag: Option<&str>, size: u32) -> Option<CoverKey> {
    Some(CoverKey::new(item_id, tag?, size))
}

/// A list row with a small cover, a title and one line below it.
pub fn media_row<'a>(
    handle: Option<&'a Handle>,
    title: &'a str,
    subtitle: Option<String>,
    page: Page,
) -> Element<'a, Page> {
    let mut names = column![text(title).wrapping(text::Wrapping::None)].spacing(2);
    if let Some(subtitle) = subtitle {
        names = names.push(
            text(subtitle)
                .size(13)
                .wrapping(text::Wrapping::None)
                .style(muted),
        );
    }
    button(
        iced::widget::row![
            cover(handle, 40.0, 1.0),
            container(names).width(Fill).clip(true)
        ]
        .spacing(12)
        .align_y(iced::Alignment::Center),
    )
    .width(Fill)
    .height(track_row::HEIGHT)
    .padding([0, 12])
    .style(button::text)
    .on_press(page)
    .into()
}

/// A cell: a big cover with a title and one line below it, `CELL_COVER` wide.
pub fn media_cell<'a>(
    handle: Option<&'a Handle>,
    title: &'a str,
    subtitle: Option<String>,
    page: Page,
) -> Element<'a, Page> {
    let mut content = column![
        cover(handle, CELL_COVER, 1.0),
        text(title).size(14).wrapping(text::Wrapping::None),
    ]
    .spacing(4)
    .width(CELL_COVER);
    if let Some(subtitle) = subtitle {
        content = content.push(
            text(subtitle)
                .size(12)
                .wrapping(text::Wrapping::None)
                .style(muted),
        );
    }
    button(content)
        .padding(0)
        .style(button::text)
        .on_press(page)
        .into()
}

pub fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.palette().text.scale_alpha(0.6)),
    }
}

/// `1 song` or `12 songs`.
pub fn count_label(count: i64, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

/// Pixel size covers are fetched at for rows.
pub const ROW_COVER_SIZE: u32 = COVER_SIZE;

/// A store with one account and its id, for tests.
#[cfg(test)]
pub async fn test_store() -> (Store, AccountId) {
    use lira_core::model::{AccountKind, Session};
    let store = Store::open_in_memory().unwrap();
    let session = Session {
        server_id: "server".into(),
        server_url: "http://server".into(),
        server_name: "Server".into(),
        user_id: "user".into(),
        user_name: "User".into(),
    };
    let account = store
        .upsert_account(AccountKind::Jellyfin, &session)
        .await
        .unwrap();
    (store, account)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_worded_in_the_singular_and_plural() {
        assert_eq!(count_label(1, "song", "songs"), "1 song");
        assert_eq!(count_label(0, "song", "songs"), "0 songs");
        assert_eq!(count_label(12, "song", "songs"), "12 songs");
    }

    #[test]
    fn an_item_has_a_cover_only_with_an_image_tag() {
        assert_eq!(
            image_key("a1", Some("t"), 80),
            Some(CoverKey::new("a1", "t", 80))
        );
        assert_eq!(image_key("a1", None, 80), None);
    }
}
