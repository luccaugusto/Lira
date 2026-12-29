//! Favourite songs, albums and artists, one tab each.

use iced::widget::{button, column, row};
use iced::{Element, Subscription, Task};
use lira_core::model::AccountId;
use lira_core::store::library::ListFilter;

use crate::library::LibraryList;
use crate::screen::{albums, artists, songs};
use crate::services::Services;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Songs,
    Albums,
    Artists,
}

impl Tab {
    const ALL: [Tab; 3] = [Tab::Songs, Tab::Albums, Tab::Artists];

    fn label(self) -> &'static str {
        match self {
            Tab::Songs => "Songs",
            Tab::Albums => "Albums",
            Tab::Artists => "Artists",
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Tab(Tab),
    Songs(songs::Message),
    Albums(albums::Message),
    Artists(artists::Message),
}

enum List {
    Songs(songs::Screen),
    Albums(albums::Screen),
    Artists(artists::Screen),
}

pub struct Favourites {
    account: AccountId,
    key: u64,
    tab: Tab,
    list: List,
}

const FAVOURITES: ListFilter = ListFilter {
    favorites_only: true,
    downloaded_only: false,
};

impl Favourites {
    pub fn new(account: AccountId, key: u64) -> Self {
        Self {
            account,
            key,
            tab: Tab::Songs,
            list: list(Tab::Songs, account, key),
        }
    }

    pub fn update(&mut self, message: Message, services: &Services) -> Task<Message> {
        match (message, &mut self.list) {
            (Message::Tab(tab), _) => {
                if tab != self.tab {
                    self.tab = tab;
                    self.list = list(tab, self.account, self.key);
                }
                Task::none()
            }
            (Message::Songs(message), List::Songs(screen)) => {
                screen.update(message, services).map(Message::Songs)
            }
            (Message::Albums(message), List::Albums(screen)) => {
                screen.update(message, services).map(Message::Albums)
            }
            (Message::Artists(message), List::Artists(screen)) => {
                screen.update(message, services).map(Message::Artists)
            }
            // A load that finished after the tab changed.
            _ => Task::none(),
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let tabs = row(Tab::ALL.iter().map(|&tab| {
            let style = if tab == self.tab {
                button::primary
            } else {
                button::secondary
            };
            button(iced::widget::text(tab.label()))
                .style(style)
                .on_press(Message::Tab(tab))
                .into()
        }))
        .spacing(8)
        .padding(12);
        let content = match &self.list {
            List::Songs(screen) => screen.view().map(Message::Songs),
            List::Albums(screen) => screen.view().map(Message::Albums),
            List::Artists(screen) => screen.view().map(Message::Artists),
        };
        column![tabs, content].into()
    }

    pub fn restore_scroll<M: Send + 'static>(&self) -> Task<M> {
        match &self.list {
            List::Songs(screen) => screen.restore_scroll(),
            List::Albums(screen) => screen.restore_scroll(),
            List::Artists(screen) => screen.restore_scroll(),
        }
    }

    pub fn subscription(&self, services: &Services) -> Subscription<Message> {
        match &self.list {
            List::Songs(screen) => screen.subscription(services).map(Message::Songs),
            List::Albums(screen) => screen.subscription(services).map(Message::Albums),
            List::Artists(screen) => screen.subscription(services).map(Message::Artists),
        }
    }
}

/// Each tab's list gets its own subscription key, so switching back to a tab loads it afresh.
fn list(tab: Tab, account: AccountId, key: u64) -> List {
    let key = key << 2 | tab as u64;
    match tab {
        Tab::Songs => List::Songs(LibraryList::new(
            songs::Songs { filter: FAVOURITES },
            account,
            key,
        )),
        Tab::Albums => List::Albums(LibraryList::new(
            albums::Albums { filter: FAVOURITES },
            account,
            key,
        )),
        Tab::Artists => List::Artists(LibraryList::new(
            artists::Artists { filter: FAVOURITES },
            account,
            key,
        )),
    }
}

impl Message {
    /// The page a row of the current tab asked for.
    pub fn opened(&self) -> Option<&crate::navigation::Page> {
        use crate::library::Message as List;
        match self {
            Message::Songs(List::Open(page))
            | Message::Albums(List::Open(page))
            | Message::Artists(List::Open(page)) => Some(page),
            _ => None,
        }
    }

    /// The change to what plays that the songs tab asked for.
    pub fn playback(&self) -> Option<&crate::message::Playback> {
        match self {
            Message::Songs(crate::library::Message::Playback(playback)) => Some(playback),
            _ => None,
        }
    }
}
