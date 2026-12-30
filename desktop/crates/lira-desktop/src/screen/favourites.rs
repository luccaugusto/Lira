//! Favourite songs, albums and artists, one tab each: the signed-in Jellyfin account's, then
//! the local account's with a "Local" badge.

use futures::FutureExt;
use futures::future::BoxFuture;
use iced::widget::image::Handle;
use iced::widget::{Space, button, column, container, row};
use iced::{Element, Fill, Subscription, Task};
use lira_core::downloads::CollectionKind;
use lira_core::model::{AccountId, Album, Artist, SourcedTrack, Track};
use lira_core::store::{Store, StoreError};

use crate::covers::CoverKey;
use crate::library::{
    self, CELL_COVER_SIZE, GRID, LIST, LibraryList, PlayFrom, Source, badged_media_row, image_key,
    library_changes, media_cell,
};
use crate::message::Playback;
use crate::navigation::Page;
use crate::screen::downloads::{DownloadToggle, ToggleMessage};
use crate::screen::songs::SONGS_TO_QUEUE;
use crate::screen::{albums, artists};
use crate::services::Services;
use crate::widget::track_row::{self, SongStates, song_row};

/// Whose favourites a tab lists.
#[derive(Debug, Clone, Copy)]
pub struct Accounts {
    pub signed_in: Option<AccountId>,
    pub local: AccountId,
    pub downloaded_only: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct FavouriteSongs(pub Accounts);
#[derive(Debug, Clone, Copy)]
pub struct FavouriteAlbums(pub Accounts);
#[derive(Debug, Clone, Copy)]
pub struct FavouriteArtists(pub Accounts);

impl Source for FavouriteSongs {
    type Item = (AccountId, Track);

    fn layout(&self) -> crate::widget::virtual_list::Layout {
        LIST
    }

    fn empty(&self) -> &'static str {
        "No favourite songs yet."
    }

    fn count(&self, store: Store, _: AccountId) -> BoxFuture<'static, Result<i64, StoreError>> {
        let Accounts {
            signed_in,
            local,
            downloaded_only,
        } = self.0;
        async move {
            store
                .count_favorite_tracks(signed_in, local, downloaded_only)
                .await
        }
        .boxed()
    }

    fn page(
        &self,
        store: Store,
        _: AccountId,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'static, Result<Vec<Self::Item>, StoreError>> {
        let Accounts {
            signed_in,
            local,
            downloaded_only,
        } = self.0;
        async move {
            store
                .favorite_tracks(signed_in, local, downloaded_only, offset, limit)
                .await
        }
        .boxed()
    }

    fn cover(&self, (account, track): &Self::Item) -> Option<CoverKey> {
        let mut key = track_row::cover_key(track)?;
        key.local = *account == self.0.local;
        Some(key)
    }

    fn row<'a>(
        &self,
        _: AccountId,
        index: usize,
        (account, track): &'a Self::Item,
        cover: Option<&'a Handle>,
        states: &SongStates,
    ) -> Element<'a, library::Message<Self::Item>> {
        song_row(*account, track, states)
            .cover(cover)
            .badge(*account == self.0.local)
            .on_press(library::Message::Play(PlayFrom::Item(index)))
            .on_add_to_queue(library::Message::Playback(Playback::AddToQueue(vec![
                SourcedTrack::new(*account, track.clone()),
            ])))
            .edits(states.can_edit(*account), library::Message::Edit)
            .into()
    }

    fn downloaded_only(&self) -> Option<bool> {
        Some(self.0.downloaded_only)
    }

    fn set_downloaded_only(&mut self, on: bool) {
        self.0.downloaded_only = on;
    }

    /// A tap plays that song and the ones after it, up to [`SONGS_TO_QUEUE`].
    fn play(
        &self,
        store: Store,
        _: AccountId,
        from: PlayFrom,
    ) -> Option<BoxFuture<'static, Result<Playback, StoreError>>> {
        let PlayFrom::Item(index) = from else {
            return None;
        };
        let Accounts {
            signed_in,
            local,
            downloaded_only,
        } = self.0;
        Some(
            async move {
                let tracks = store
                    .favorite_tracks(
                        signed_in,
                        local,
                        downloaded_only,
                        index as i64,
                        SONGS_TO_QUEUE,
                    )
                    .await?;
                Ok(Playback::Play {
                    tracks: tracks
                        .into_iter()
                        .map(|(account, track)| SourcedTrack::new(account, track))
                        .collect(),
                    start: Some(0),
                    source: "Favourites".to_string(),
                })
            }
            .boxed(),
        )
    }
}

impl Source for FavouriteAlbums {
    type Item = (AccountId, Album);

    fn layout(&self) -> crate::widget::virtual_list::Layout {
        GRID
    }

    fn empty(&self) -> &'static str {
        "No favourite albums yet."
    }

    fn count(&self, store: Store, _: AccountId) -> BoxFuture<'static, Result<i64, StoreError>> {
        let Accounts {
            signed_in,
            local,
            downloaded_only,
        } = self.0;
        async move {
            store
                .count_favorite_albums(signed_in, local, downloaded_only)
                .await
        }
        .boxed()
    }

    fn page(
        &self,
        store: Store,
        _: AccountId,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'static, Result<Vec<Self::Item>, StoreError>> {
        let Accounts {
            signed_in,
            local,
            downloaded_only,
        } = self.0;
        async move {
            store
                .favorite_albums(signed_in, local, downloaded_only, offset, limit)
                .await
        }
        .boxed()
    }

    fn cover(&self, (account, album): &Self::Item) -> Option<CoverKey> {
        let mut key = image_key(&album.id, album.image_tag.as_deref(), CELL_COVER_SIZE)?;
        key.local = *account == self.0.local;
        Some(key)
    }

    fn row<'a>(
        &self,
        _: AccountId,
        _: usize,
        (account, album): &'a Self::Item,
        cover: Option<&'a Handle>,
        _: &SongStates,
    ) -> Element<'a, library::Message<Self::Item>> {
        let mut subtitle = albums::subtitle(album);
        if *account == self.0.local {
            subtitle.push_str(" · Local");
        }
        let page = Page::of(*account, Page::Album(album.id.clone()));
        Element::from(
            container(media_cell(cover, &album.name, Some(subtitle), page)).center_x(Fill),
        )
        .map(library::Message::Open)
    }

    fn downloaded_only(&self) -> Option<bool> {
        Some(self.0.downloaded_only)
    }

    fn set_downloaded_only(&mut self, on: bool) {
        self.0.downloaded_only = on;
    }
}

impl Source for FavouriteArtists {
    type Item = (AccountId, Artist);

    fn layout(&self) -> crate::widget::virtual_list::Layout {
        LIST
    }

    fn empty(&self) -> &'static str {
        "No favourite artists yet."
    }

    fn count(&self, store: Store, _: AccountId) -> BoxFuture<'static, Result<i64, StoreError>> {
        let Accounts {
            signed_in,
            local,
            downloaded_only,
        } = self.0;
        async move {
            store
                .count_favorite_artists(signed_in, local, downloaded_only)
                .await
        }
        .boxed()
    }

    fn page(
        &self,
        store: Store,
        _: AccountId,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'static, Result<Vec<Self::Item>, StoreError>> {
        let Accounts {
            signed_in,
            local,
            downloaded_only,
        } = self.0;
        async move {
            store
                .favorite_artists(signed_in, local, downloaded_only, offset, limit)
                .await
        }
        .boxed()
    }

    fn cover(&self, (account, artist): &Self::Item) -> Option<CoverKey> {
        let mut key = artists::cover_key(artist)?;
        key.local = *account == self.0.local;
        Some(key)
    }

    fn row<'a>(
        &self,
        _: AccountId,
        _: usize,
        (account, artist): &'a Self::Item,
        cover: Option<&'a Handle>,
        _: &SongStates,
    ) -> Element<'a, library::Message<Self::Item>> {
        badged_media_row(
            cover,
            &artist.name,
            None,
            Page::of(*account, Page::Artist(artist.id.clone())),
            *account == self.0.local,
        )
        .map(library::Message::Open)
    }

    fn downloaded_only(&self) -> Option<bool> {
        Some(self.0.downloaded_only)
    }

    fn set_downloaded_only(&mut self, on: bool) {
        self.0.downloaded_only = on;
    }
}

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
    Songs(library::Message<<FavouriteSongs as Source>::Item>),
    Albums(library::Message<<FavouriteAlbums as Source>::Item>),
    Artists(library::Message<<FavouriteArtists as Source>::Item>),
    Download(ToggleMessage),
}

enum List {
    Songs(LibraryList<FavouriteSongs>),
    Albums(LibraryList<FavouriteAlbums>),
    Artists(LibraryList<FavouriteArtists>),
}

pub struct Favourites {
    signed_in: Option<AccountId>,
    local: AccountId,
    key: u64,
    tab: Tab,
    list: List,
    /// Downloads the Jellyfin account's favourite songs; `None` without one.
    download: Option<DownloadToggle>,
}

impl Favourites {
    pub fn new(signed_in: Option<AccountId>, local: AccountId, key: u64) -> Self {
        let accounts = Accounts {
            signed_in,
            local,
            downloaded_only: false,
        };
        Self {
            signed_in,
            local,
            key,
            tab: Tab::Songs,
            list: list(Tab::Songs, accounts, key),
            download: signed_in
                .map(|account| DownloadToggle::new(CollectionKind::Favourites, "", account, key)),
        }
    }

    fn accounts(&self) -> Accounts {
        Accounts {
            signed_in: self.signed_in,
            local: self.local,
            downloaded_only: self.downloaded_only(),
        }
    }

    pub fn update(&mut self, message: Message, services: &Services) -> Task<Message> {
        match (message, &mut self.list) {
            (Message::Tab(tab), _) => {
                if tab != self.tab {
                    let accounts = self.accounts();
                    self.tab = tab;
                    self.list = list(tab, accounts, self.key);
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
            (Message::Download(message), _) => match &mut self.download {
                Some(download) => download
                    .update(message, &services.downloads)
                    .map(Message::Download),
                None => Task::none(),
            },
            // A load that finished after the tab changed.
            _ => Task::none(),
        }
    }

    fn downloaded_only(&self) -> bool {
        let accounts = match &self.list {
            List::Songs(screen) => screen.source().0,
            List::Albums(screen) => screen.source().0,
            List::Artists(screen) => screen.source().0,
        };
        accounts.downloaded_only
    }

    pub fn view<'a>(&'a self, states: &'a SongStates) -> Element<'a, Message> {
        let mut tabs = row(Tab::ALL.iter().map(|&tab| {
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
        .push(Space::new().width(Fill))
        .padding(12);
        if let Some(download) = &self.download {
            tabs = tabs.push(download.view().map(Message::Download));
        }
        let content = match &self.list {
            List::Songs(screen) => screen.view(states).map(Message::Songs),
            List::Albums(screen) => screen.view(states).map(Message::Albums),
            List::Artists(screen) => screen.view(states).map(Message::Artists),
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
        let list = match &self.list {
            List::Songs(screen) => screen.subscription(services).map(Message::Songs),
            List::Albums(screen) => screen.subscription(services).map(Message::Albums),
            List::Artists(screen) => screen.subscription(services).map(Message::Artists),
        };
        let Some(download) = &self.download else {
            return list;
        };
        // Favourites change with the library, and with them how many are downloaded.
        let favourites_changed = library_changes(("favourites", self.key), &services.store)
            .map(|_| ToggleMessage::Changed);
        let download =
            Subscription::batch([download.subscription(&services.store), favourites_changed]);
        Subscription::batch([list, download.map(Message::Download)])
    }
}

/// Each tab's list gets its own subscription key, so switching back to a tab loads it afresh.
fn list(tab: Tab, accounts: Accounts, key: u64) -> List {
    let key = key << 2 | tab as u64;
    let account = accounts.signed_in.unwrap_or(accounts.local);
    match tab {
        Tab::Songs => List::Songs(LibraryList::new(FavouriteSongs(accounts), account, key)),
        Tab::Albums => List::Albums(LibraryList::new(FavouriteAlbums(accounts), account, key)),
        Tab::Artists => List::Artists(LibraryList::new(FavouriteArtists(accounts), account, key)),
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

    /// The change to the library that the songs tab asked for.
    pub fn edit(&self) -> Option<&crate::message::Edit> {
        match self {
            Message::Songs(crate::library::Message::Edit(edit)) => Some(edit),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::test_store;
    use crate::screen::songs::test_track;

    #[tokio::test]
    async fn favourite_songs_of_both_accounts_play_from_the_tapped_one() {
        let (store, jellyfin) = test_store().await;
        let local = store.local_account().await.unwrap();
        let favourite = |id: &str| Track {
            is_favorite: true,
            ..test_track(id, id)
        };
        store
            .upsert_tracks(jellyfin, vec![favourite("j1"), test_track("j2", "j2")])
            .await
            .unwrap();
        store
            .upsert_tracks(local, vec![favourite("l1")])
            .await
            .unwrap();
        let songs = FavouriteSongs(Accounts {
            signed_in: Some(jellyfin),
            local,
            downloaded_only: false,
        });

        assert_eq!(songs.count(store.clone(), jellyfin).await.unwrap(), 2);
        let page = songs.page(store.clone(), jellyfin, 0, 10).await.unwrap();
        assert_eq!(page[1].0, local);
        assert!(songs.cover(&page[1]).unwrap().local);
        assert!(!songs.cover(&page[0]).unwrap().local);

        assert!(
            songs
                .play(store.clone(), jellyfin, PlayFrom::Start)
                .is_none()
        );
        match songs
            .play(store, jellyfin, PlayFrom::Item(0))
            .unwrap()
            .await
            .unwrap()
        {
            Playback::Play { tracks, source, .. } => {
                let refs: Vec<_> = tracks
                    .iter()
                    .map(|t| (t.account, t.track.id.as_str()))
                    .collect();
                assert_eq!(refs, [(jellyfin, "j1"), (local, "l1")]);
                assert_eq!(source, "Favourites");
            }
            other => panic!("expected a play, got {other:?}"),
        }
    }
}
