//! What the library screens share: a paged list of one kind of item that follows the
//! database, and the rows and cells that show albums, artists and playlists.
//!
//! A screen with a paged list owns a [`LibraryList`] over a [`Source`]. The list re-counts and
//! reloads its pages when the `Library` topic changes, at most once per [`RELOAD_INTERVAL`]
//! (its subscription emits once on start, which is also how it first loads), and loads covers
//! for the items in view. Lists whose source can filter show a "Downloaded" toggle above them;
//! while it is on, the list also reloads when the `Downloads` topic changes.

use std::fmt::Debug;
use std::time::Duration;

use futures::future::BoxFuture;
use iced::widget::image::Handle;
use iced::widget::scrollable::AbsoluteOffset;
use iced::widget::{Id, button, center, column, container, operation, row, text};
use iced::{Element, Fill, Subscription, Task, Theme};
use lira_core::model::{AccountId, TrackRef};
use lira_core::store::{Store, StoreError, Topic};

use crate::app::throttled_watch;
use crate::covers::{CoverCache, CoverKey};
use crate::message::{Edit, Playback};
use crate::navigation::Page;
use crate::screen::downloads::download_changes;
use crate::services::Services;
use crate::widget::cover::{self, Covers, cover};
use crate::widget::track_row::{self, COVER_SIZE, SongStates};
use crate::widget::virtual_list::{Layout, LoadPage, Pages, Viewport, virtual_list};

/// The shortest time between two reloads of a screen while the library keeps changing, as it
/// does page by page during a sync.
pub const RELOAD_INTERVAL: Duration = Duration::from_millis(500);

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
    /// The row of `item` of `account`, the list's item number `index`.
    fn row<'a>(
        &self,
        account: AccountId,
        index: usize,
        item: &'a Self::Item,
        cover: Option<&'a Handle>,
        states: &SongStates,
    ) -> Element<'a, Message<Self::Item>>;
    /// Whether only items with downloaded songs are listed; `None` for lists without that filter.
    fn downloaded_only(&self) -> Option<bool> {
        None
    }
    fn set_downloaded_only(&mut self, _on: bool) {}
    /// What playing the list from `from` plays, read from the database; `None` for lists that
    /// don't play.
    fn play(
        &self,
        _store: Store,
        _account: AccountId,
        _from: PlayFrom,
    ) -> Option<BoxFuture<'static, Result<Playback, StoreError>>> {
        None
    }
    /// Every song the list shows, for adding them all to a playlist; `None` for lists that don't
    /// offer it.
    fn track_refs(
        &self,
        _store: Store,
        _account: AccountId,
    ) -> Option<BoxFuture<'static, Result<Vec<TrackRef>, StoreError>>> {
        None
    }
}

/// Where a song list starts playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayFrom {
    /// The song a row shows, by its number in the list.
    Item(usize),
    Start,
    Shuffle,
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
    Play(PlayFrom),
    /// Playing or collecting the list's songs failed.
    Failed(String),
    /// A change to what plays; the app handles it.
    Playback(Playback),
    DownloadedOnly(bool),
    /// Collects the list's songs to add them to a playlist.
    AddAllToPlaylist,
    /// A change to the library; the app handles it.
    Edit(Edit),
    /// A row asked to remove its item, by its number in the list; the screen handles it.
    Remove(usize),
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
    local: bool,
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
            local: false,
        }
    }

    /// A list of local items: their covers are local files and nothing is downloaded.
    pub fn local(mut self) -> Self {
        self.covers = Covers::local();
        self.local = true;
        self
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
            Message::Play(from) => match self.source.play(store.clone(), self.account, from) {
                Some(songs) => Task::perform(songs, |result| match result {
                    Ok(playback) => Message::Playback(playback),
                    Err(error) => Message::Failed(error.to_string()),
                }),
                None => Task::none(),
            },
            Message::AddAllToPlaylist => {
                let Some(refs) = self.source.track_refs(store.clone(), self.account) else {
                    return Task::none();
                };
                Task::perform(refs, |result| match result {
                    Ok(refs) => Message::Edit(Edit::AddToPlaylist(refs)),
                    Err(error) => Message::Failed(error.to_string()),
                })
            }
            Message::Failed(error) => {
                self.error = Some(error);
                Task::none()
            }
            Message::DownloadedOnly(on) => {
                if self.source.downloaded_only() == Some(on) {
                    return Task::none();
                }
                self.source.set_downloaded_only(on);
                let top = AbsoluteOffset {
                    x: None,
                    y: Some(0.0),
                };
                Task::batch([
                    self.apply(Message::Changed, store, covers),
                    operation::scroll_to(self.scroll_id(), top),
                ])
            }
            Message::Open(_) | Message::Playback(_) | Message::Edit(_) | Message::Remove(_) => {
                Task::none()
            }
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

    /// The item numbered `index`, if its page is loaded.
    pub fn item(&self, index: usize) -> Option<&S::Item> {
        self.pages.get(index)
    }

    /// The source, e.g. to carry its filter over to another list.
    pub fn source(&self) -> &S {
        &self.source
    }

    pub fn view<'a>(&'a self, states: &'a SongStates) -> Element<'a, Message<S::Item>> {
        let downloaded_only = self.source.downloaded_only().filter(|_| !self.local);
        let body: Element<'a, Message<S::Item>> = if self.total == Some(0) && self.error.is_none() {
            let empty = match downloaded_only {
                Some(true) => "Nothing downloaded here yet.",
                _ => self.source.empty(),
            };
            center(text(empty)).into()
        } else {
            let list = virtual_list(
                &self.pages,
                |index, item| {
                    let handle = self
                        .source
                        .cover(item)
                        .and_then(|key| self.covers.get(&key));
                    self.source.row(self.account, index, item, handle, states)
                },
                Message::Scrolled,
            )
            .id(self.scroll_id());
            match &self.error {
                Some(error) => column![
                    text(error).style(text::danger),
                    container(list).width(Fill).height(Fill)
                ]
                .spacing(8)
                .into(),
                None => list.into(),
            }
        };
        match downloaded_only {
            Some(on) => column![row![downloaded_toggle(on)].padding([4, 12]), body]
                .spacing(4)
                .into(),
            None => body,
        }
    }

    pub fn subscription(&self, services: &Services) -> Subscription<Message<S::Item>> {
        let library = library_changes(("library", self.account, self.key), &services.store)
            .map(|_| Message::Changed);
        if self.source.downloaded_only() != Some(true) {
            return library;
        }
        // What is downloaded changes while songs download.
        let downloads = download_changes(
            ("library-downloads", self.account, self.key),
            &services.store,
        )
        .map(|_| Message::Changed);
        Subscription::batch([library, downloads])
    }

    fn scroll_id(&self) -> Id {
        Id::from(format!("library-list-{}", self.key))
    }

    /// Scrolls the list back to where it was, for when it is shown again: a new scrollable
    /// starts at the top.
    pub fn restore_scroll<M: Send + 'static>(&self) -> Task<M> {
        let offset = AbsoluteOffset {
            x: None,
            y: Some(self.pages.viewport().offset),
        };
        operation::scroll_to(self.scroll_id(), offset)
    }
}

/// Emits once at start, then after library changes at most once per [`RELOAD_INTERVAL`].
/// `id` names the subscription, as for [`crate::app::watch`].
pub fn library_changes<I: std::hash::Hash + 'static>(id: I, store: &Store) -> Subscription<()> {
    throttled_watch(id, store.changes(Topic::Library), RELOAD_INTERVAL).map(|_| ())
}

/// Shows only what has downloaded songs, i.e. what can play offline.
fn downloaded_toggle<'a, T: Clone + 'a>(on: bool) -> Element<'a, Message<T>> {
    let style = if on {
        button::primary
    } else {
        button::secondary
    };
    button(text("Downloaded"))
        .style(style)
        .on_press(Message::DownloadedOnly(!on))
        .into()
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
    badged_media_row(handle, title, subtitle, page, false)
}

/// A [`media_row`] with the "Local" badge when `local`, for lists that mix accounts.
pub fn badged_media_row<'a>(
    handle: Option<&'a Handle>,
    title: &'a str,
    subtitle: Option<String>,
    page: Page,
    local: bool,
) -> Element<'a, Page> {
    let tip = track_row::full_text_on_hover(
        container(text(title).wrapping(text::Wrapping::None))
            .width(Fill)
            .clip(true),
        subtitle.as_deref(),
        title,
    );
    let mut names = column![tip].spacing(2);
    if let Some(subtitle) = subtitle {
        names = names.push(
            text(subtitle)
                .size(13)
                .wrapping(text::Wrapping::None)
                .style(muted),
        );
    }
    let mut content = iced::widget::row![
        cover(handle, 40.0, 1.0),
        container(names).width(Fill).clip(true)
    ]
    .spacing(12)
    .align_y(iced::Alignment::Center);
    if local {
        content = content.push(track_row::local_badge(1.0));
    }
    button(content)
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
    let clipped = |line| container(line).width(CELL_COVER).clip(true);
    let mut names =
        column![clipped(text(title).size(14).wrapping(text::Wrapping::None))].spacing(4);
    let tip_subtitle = subtitle.clone();
    if let Some(subtitle) = subtitle {
        names = names.push(clipped(
            text(subtitle)
                .size(12)
                .wrapping(text::Wrapping::None)
                .style(muted),
        ));
    }
    let content = column![
        cover(handle, CELL_COVER, 1.0),
        track_row::full_text_on_hover(names, tip_subtitle.as_deref(), title),
    ]
    .spacing(4)
    .width(CELL_COVER);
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

/// A cover cache whose source has no covers, and the directory it keeps them in, for tests.
#[cfg(test)]
pub fn test_covers() -> (tempfile::TempDir, CoverCache) {
    struct NoCovers;

    #[async_trait::async_trait]
    impl crate::covers::CoverSource for NoCovers {
        async fn fetch(&self, _: &CoverKey) -> anyhow::Result<Vec<u8>> {
            anyhow::bail!("no covers")
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let cache = CoverCache::new(
        dir.path().join("covers"),
        std::sync::Arc::new(NoCovers),
        None,
    );
    (dir, cache)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_list_has_its_own_scrollable() {
        let list = |key| LibraryList::new(crate::screen::songs::Songs::default(), 1, key);
        assert_eq!(list(3).scroll_id(), list(3).scroll_id());
        assert_ne!(list(3).scroll_id(), list(4).scroll_id());
    }

    #[tokio::test]
    async fn the_downloaded_toggle_filters_the_list() {
        let (store, account) = test_store().await;
        let (_dir, covers) = test_covers();
        let mut list = LibraryList::new(crate::screen::songs::Songs::default(), account, 1);
        assert_eq!(list.source().downloaded_only(), Some(false));

        let _ = list.apply(Message::DownloadedOnly(true), &store, &covers);

        assert_eq!(list.source().downloaded_only(), Some(true));
        assert_eq!(list.query, 1, "the list is counted again");
    }

    #[test]
    fn lists_without_the_filter_have_no_toggle() {
        let list = LibraryList::new(
            crate::screen::playlist::PlaylistTracks {
                id: "p1".into(),
                local: None,
            },
            1,
            1,
        );
        assert_eq!(list.source().downloaded_only(), None);
    }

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
