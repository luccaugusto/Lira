//! What fills the signed-in layout's content area: a section's list or a page opened from a row.

use iced::widget::{center, text};
use iced::{Element, Subscription, Task};
use lira_core::model::AccountId;

use crate::app::Section;
use crate::library::LibraryList;
use crate::message::{Edit, Playback};
use crate::navigation::Page;
use crate::screen::{
    album, albums, artist, artists, downloads, favourites, home, local, playlist, playlists,
    search, songs,
};
use crate::services::Services;
use crate::widget::track_row::SongStates;

pub enum Content {
    Home(home::Home),
    Albums(albums::Screen),
    Artists(artists::Screen),
    Songs(songs::Screen),
    Playlists(playlists::PlaylistsScreen),
    Favourites(favourites::Favourites),
    Search(search::Search),
    Album(album::AlbumPage),
    Artist(artist::ArtistPage),
    Playlist(playlist::PlaylistPage),
    Downloads(downloads::DownloadsScreen),
    Local(local::LocalScreen),
    /// The shell shows its own account screen.
    Account,
}

#[derive(Debug, Clone)]
pub enum Message {
    Home(home::Message),
    Albums(albums::Message),
    Artists(artists::Message),
    Songs(songs::Message),
    Playlists(playlists::Message),
    Favourites(favourites::Message),
    Search(search::Message),
    Album(album::Message),
    Artist(artist::Message),
    Playlist(playlist::Message),
    Downloads(downloads::Message),
    Local(local::Message),
}

impl Message {
    /// The page a row asked to open; the app opens it instead of routing the message.
    pub fn opened(&self) -> Option<&Page> {
        use crate::library::Message as List;
        match self {
            Message::Home(home::Message::Open(page))
            | Message::Albums(List::Open(page))
            | Message::Artists(List::Open(page))
            | Message::Songs(List::Open(page))
            | Message::Search(search::Message::Open(page))
            | Message::Album(album::Message::Open(page))
            | Message::Artist(artist::Message::Open(page))
            | Message::Playlist(playlist::Message::List(List::Open(page)))
            | Message::Downloads(downloads::Message::Open(page)) => Some(page),
            Message::Favourites(message) => message.opened(),
            Message::Playlists(message) => message.opened(),
            Message::Local(message) => message.opened(),
            _ => None,
        }
    }

    /// Whether the entry asked to be closed, as a deleted playlist's page does.
    pub fn closes(&self) -> bool {
        matches!(self, Message::Playlist(playlist::Message::Deleted(Ok(()))))
    }

    /// The change to what plays a screen asked for; the app makes it instead of routing the
    /// message.
    pub fn playback(&self) -> Option<&Playback> {
        use crate::library::Message as List;
        match self {
            Message::Songs(List::Playback(playback))
            | Message::Playlist(playlist::Message::List(List::Playback(playback)))
            | Message::Search(search::Message::Playback(playback))
            | Message::Album(album::Message::Playback(playback))
            | Message::Artist(artist::Message::Playback(playback)) => Some(playback),
            Message::Favourites(message) => message.playback(),
            Message::Local(message) => message.playback(),
            _ => None,
        }
    }

    /// The change to the library a screen asked for; the app makes it instead of routing the
    /// message.
    pub fn edit(&self) -> Option<&Edit> {
        use crate::library::Message as List;
        match self {
            Message::Songs(List::Edit(edit))
            | Message::Playlist(playlist::Message::List(List::Edit(edit)))
            | Message::Search(search::Message::Edit(edit))
            | Message::Album(album::Message::Edit(edit))
            | Message::Artist(artist::Message::Edit(edit)) => Some(edit),
            Message::Favourites(message) => message.edit(),
            Message::Local(message) => message.edit(),
            _ => None,
        }
    }
}

impl Content {
    /// `key` names this content among the others of the account, for its subscriptions.
    /// Playlists and Favourites also list the `local` account's.
    pub fn section(section: Section, account: AccountId, local: AccountId, key: u64) -> Self {
        let signed_in = (account != local).then_some(account);
        match section {
            Section::Home => Content::Home(home::Home::new(account, key)),
            Section::Albums => {
                Content::Albums(LibraryList::new(albums::Albums::default(), account, key))
            }
            Section::Artists => {
                Content::Artists(LibraryList::new(artists::Artists::default(), account, key))
            }
            Section::Songs => {
                Content::Songs(LibraryList::new(songs::Songs::default(), account, key))
            }
            Section::Playlists => {
                Content::Playlists(playlists::PlaylistsScreen::new(signed_in, local, key))
            }
            Section::Favourites => {
                Content::Favourites(favourites::Favourites::new(signed_in, local, key))
            }
            Section::Downloads => Content::Downloads(downloads::DownloadsScreen::new(account, key)),
            Section::Local => Content::Local(local::LocalScreen::new(account, key)),
            Section::Account => Content::Account,
        }
    }

    /// `local` says `account` is the local one. A [`Page::Of`] must be resolved first.
    pub fn page(page: Page, account: AccountId, local: bool, key: u64) -> Self {
        match page {
            Page::Album(id) => {
                let page = album::AlbumPage::new(id, account, key);
                Content::Album(if local { page.local_covers() } else { page })
            }
            Page::Artist(id) => {
                let page = artist::ArtistPage::new(id, account, key);
                Content::Artist(if local { page.local_covers() } else { page })
            }
            Page::Playlist { id, name } => {
                Content::Playlist(playlist::PlaylistPage::new(id, name, account, local, key))
            }
            // The shell resolves the page's account before opening it.
            Page::Of(_, page) => Content::page(*page, account, local, key),
        }
    }

    pub fn is_search(&self) -> bool {
        matches!(self, Content::Search(_))
    }

    /// Scrolls this content back to where it was, for when it returns to the top.
    pub fn restore_scroll<M: Send + 'static>(&self) -> Task<M> {
        match self {
            Content::Albums(screen) => screen.restore_scroll(),
            Content::Artists(screen) => screen.restore_scroll(),
            Content::Songs(screen) => screen.restore_scroll(),
            Content::Playlists(screen) => screen.restore_scroll(),
            Content::Favourites(screen) => screen.restore_scroll(),
            Content::Playlist(screen) => screen.list.restore_scroll(),
            Content::Local(screen) => screen.restore_scroll(),
            _ => Task::none(),
        }
    }

    pub fn update(&mut self, message: Message, services: &Services) -> Task<Message> {
        match (self, message) {
            (Content::Home(screen), Message::Home(m)) => {
                screen.update(m, services).map(Message::Home)
            }
            (Content::Albums(screen), Message::Albums(m)) => {
                screen.update(m, services).map(Message::Albums)
            }
            (Content::Artists(screen), Message::Artists(m)) => {
                screen.update(m, services).map(Message::Artists)
            }
            (Content::Songs(screen), Message::Songs(m)) => {
                screen.update(m, services).map(Message::Songs)
            }
            (Content::Playlists(screen), Message::Playlists(m)) => {
                screen.update(m, services).map(Message::Playlists)
            }
            (Content::Favourites(screen), Message::Favourites(m)) => {
                screen.update(m, services).map(Message::Favourites)
            }
            (Content::Search(screen), Message::Search(m)) => {
                screen.update(m, services).map(Message::Search)
            }
            (Content::Album(screen), Message::Album(m)) => {
                screen.update(m, services).map(Message::Album)
            }
            (Content::Artist(screen), Message::Artist(m)) => {
                screen.update(m, services).map(Message::Artist)
            }
            (Content::Playlist(screen), Message::Playlist(m)) => {
                screen.update(m, services).map(Message::Playlist)
            }
            (Content::Downloads(screen), Message::Downloads(m)) => {
                screen.update(m, services).map(Message::Downloads)
            }
            (Content::Local(screen), Message::Local(m)) => {
                screen.update(m, services).map(Message::Local)
            }
            _ => Task::none(),
        }
    }

    /// Song rows are greyed out and inert where `states` says they can't play.
    pub fn view<'a>(&'a self, states: &'a SongStates) -> Element<'a, Message> {
        match self {
            Content::Home(screen) => screen.view().map(Message::Home),
            Content::Albums(screen) => screen.view(states).map(Message::Albums),
            Content::Artists(screen) => screen.view(states).map(Message::Artists),
            Content::Songs(screen) => screen.view(states).map(Message::Songs),
            Content::Playlists(screen) => screen.view(states).map(Message::Playlists),
            Content::Favourites(screen) => screen.view(states).map(Message::Favourites),
            Content::Search(screen) => screen.view(states).map(Message::Search),
            Content::Album(screen) => screen.view(states).map(Message::Album),
            Content::Artist(screen) => screen.view(states).map(Message::Artist),
            Content::Playlist(screen) => screen.view(states).map(Message::Playlist),
            Content::Downloads(screen) => screen.view().map(Message::Downloads),
            Content::Local(screen) => screen.view(states).map(Message::Local),
            Content::Account => center(text("Nothing here yet.")).into(),
        }
    }

    pub fn subscription(&self, services: &Services) -> Subscription<Message> {
        match self {
            Content::Home(screen) => screen.subscription(services).map(Message::Home),
            Content::Albums(screen) => screen.subscription(services).map(Message::Albums),
            Content::Artists(screen) => screen.subscription(services).map(Message::Artists),
            Content::Songs(screen) => screen.subscription(services).map(Message::Songs),
            Content::Playlists(screen) => screen.subscription(services).map(Message::Playlists),
            Content::Favourites(screen) => screen.subscription(services).map(Message::Favourites),
            Content::Search(screen) => screen.subscription(services).map(Message::Search),
            Content::Album(screen) => screen.subscription(services).map(Message::Album),
            Content::Artist(screen) => screen.subscription(services).map(Message::Artist),
            Content::Playlist(screen) => screen.subscription(services).map(Message::Playlist),
            Content::Downloads(screen) => screen.subscription(services).map(Message::Downloads),
            Content::Local(screen) => screen.subscription(services).map(Message::Local),
            Content::Account => Subscription::none(),
        }
    }
}
