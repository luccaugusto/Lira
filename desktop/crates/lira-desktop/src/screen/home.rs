//! The landing page: recently added and favourite albums, and playlists.

use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::{Space, column, container, row, scrollable, text};
use iced::{Element, Fill, Subscription, Task};
use lira_core::model::AccountId;
use lira_core::store::Topic;
use lira_core::store::library::{Home as HomeData, PlaylistSummary};

use crate::app::watch;
use crate::covers::CoverKey;
use crate::library::{CELL_COVER_SIZE, image_key, media_cell};
use crate::navigation::Page;
use crate::screen::{albums, playlists};
use crate::services::Services;
use crate::widget::cover::{self, Covers};

#[derive(Debug, Clone)]
pub enum Message {
    Changed,
    Loaded(Result<HomeData, String>),
    Cover(cover::Loaded),
    Open(Page),
}

pub struct Home {
    account: AccountId,
    key: u64,
    data: Option<HomeData>,
    error: Option<String>,
    covers: Covers,
}

impl Home {
    pub fn new(account: AccountId, key: u64) -> Self {
        Self {
            account,
            key,
            data: None,
            error: None,
            covers: Covers::default(),
        }
    }

    pub fn update(&mut self, message: Message, services: &Services) -> Task<Message> {
        match message {
            Message::Changed => {
                let (store, account) = (services.store.clone(), self.account);
                Task::perform(async move { store.home(account).await }, |result| {
                    Message::Loaded(result.map_err(|e| e.to_string()))
                })
            }
            Message::Loaded(Ok(data)) => {
                self.error = None;
                let keys = cover_keys(&data);
                self.data = Some(data);
                self.covers.show(keys, &services.covers).map(Message::Cover)
            }
            Message::Loaded(Err(error)) => {
                self.error = Some(error);
                Task::none()
            }
            Message::Cover(loaded) => {
                self.covers.loaded(loaded);
                Task::none()
            }
            Message::Open(_) => Task::none(),
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let Some(data) = &self.data else {
            return match &self.error {
                Some(error) => text(error).style(text::danger).into(),
                None => Space::new().into(),
            };
        };
        if is_empty(data) {
            return container(text(
                "Nothing here yet. Your library shows up after the first sync.",
            ))
            .center(Fill)
            .into();
        }
        let mut content = column![].spacing(24).padding(16);
        if !data.recent_albums.is_empty() {
            content = content.push(shelf(
                "Recently added",
                data.recent_albums.iter().map(|album| {
                    let handle = album_cover(album).and_then(|key| self.covers.get(&key));
                    albums::cell(album, handle)
                }),
            ));
        }
        if !data.favorite_albums.is_empty() {
            content = content.push(shelf(
                "Favourite albums",
                data.favorite_albums.iter().map(|album| {
                    let handle = album_cover(album).and_then(|key| self.covers.get(&key));
                    albums::cell(album, handle)
                }),
            ));
        }
        if !data.playlists.is_empty() {
            content = content.push(shelf(
                "Playlists",
                data.playlists.iter().map(|summary| {
                    let handle = playlist_cover(summary).and_then(|key| self.covers.get(&key));
                    media_cell(
                        handle,
                        &summary.playlist.name,
                        Some(playlists::subtitle(summary)),
                        playlists::page(summary),
                    )
                }),
            ));
        }
        scrollable(content).width(Fill).height(Fill).into()
    }

    pub fn subscription(&self, services: &Services) -> Subscription<Message> {
        watch(
            ("home", self.account, self.key),
            services.store.changes(Topic::Library),
        )
        .map(|_| Message::Changed)
    }
}

fn shelf<'a>(
    title: &'a str,
    cells: impl Iterator<Item = Element<'a, Page>>,
) -> Element<'a, Message> {
    let cells: Element<'a, Page> = scrollable(row(cells).spacing(16).padding([0, 0]))
        .direction(Direction::Horizontal(Scrollbar::new()))
        .into();
    column![text(title).size(20), cells.map(Message::Open)]
        .spacing(8)
        .into()
}

fn is_empty(data: &HomeData) -> bool {
    data.recent_albums.is_empty() && data.favorite_albums.is_empty() && data.playlists.is_empty()
}

fn album_cover(album: &lira_core::model::Album) -> Option<CoverKey> {
    image_key(&album.id, album.image_tag.as_deref(), CELL_COVER_SIZE)
}

fn playlist_cover(summary: &PlaylistSummary) -> Option<CoverKey> {
    image_key(
        &summary.playlist.id,
        summary.playlist.image_tag.as_deref(),
        CELL_COVER_SIZE,
    )
}

/// The covers of every cell on the page.
fn cover_keys(data: &HomeData) -> Vec<CoverKey> {
    data.recent_albums
        .iter()
        .chain(&data.favorite_albums)
        .filter_map(album_cover)
        .chain(data.playlists.iter().filter_map(playlist_cover))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::albums::test_album;
    use crate::screen::playlists::test_summary;

    #[test]
    fn the_covers_of_every_shelf_are_asked_for() {
        let data = HomeData {
            recent_albums: vec![test_album("a1", "One")],
            favorite_albums: vec![test_album("a1", "One"), test_album("a2", "Two")],
            playlists: vec![test_summary("p1", "Mix", 3, None)],
        };
        let keys = cover_keys(&data);
        assert_eq!(keys.len(), 4);
        assert_eq!(keys[3], CoverKey::new("p1", "tag", CELL_COVER_SIZE));
        assert!(!is_empty(&data));
    }

    #[test]
    fn an_empty_library_has_nothing_to_show() {
        let data = HomeData {
            recent_albums: vec![],
            favorite_albums: vec![],
            playlists: vec![],
        };
        assert!(is_empty(&data));
        assert!(cover_keys(&data).is_empty());
    }
}
