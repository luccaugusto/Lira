//! One playlist's songs, in order. A local playlist mixes songs of any account, shows songs
//! no longer in the library as unavailable, and can be renamed, deleted and have songs removed.

use futures::FutureExt;
use futures::future::BoxFuture;
use iced::widget::image::Handle;
use iced::widget::{Id, button, column, container, row, text, text_input};
use iced::{Alignment, Element, Fill, Subscription, Task};
use lira_core::downloads::CollectionKind;
use lira_core::model::{AccountId, SourcedTrack, TrackRef};
use lira_core::playlists::LocalPlaylists;
use lira_core::store::{Store, StoreError};

use crate::covers::CoverKey;
use crate::library::{self, LIST, LibraryList, PlayFrom, Source, count_label, muted};
use crate::message::Playback;
use crate::screen::downloads::{DownloadToggle, ToggleMessage};
use crate::services::Services;
use crate::widget::track_row::{self, SongStates, song_row, unavailable_row};

const RENAME_ID: &str = "playlist-rename";

/// A playlist row; `track` is `None` for a local playlist's song that is no longer in the library.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistItem {
    pub position: i32,
    pub track: Option<SourcedTrack>,
}

pub type ListMessage = library::Message<PlaylistItem>;

#[derive(Debug, Clone)]
pub enum Message {
    List(ListMessage),
    Download(ToggleMessage),
    Rename,
    NameChanged(String),
    SaveName,
    CancelRename,
    Renamed(Result<String, String>),
    Delete,
    ConfirmDelete,
    CancelDelete,
    /// The app leaves the page once the playlist is deleted.
    Deleted(Result<(), String>),
    Removed(Result<(), String>),
}

#[derive(Debug, Clone)]
pub struct PlaylistTracks {
    pub id: String,
    /// The local account, for a local playlist.
    pub local: Option<AccountId>,
}

impl PlaylistTracks {
    async fn local_items(
        store: Store,
        id: String,
    ) -> Result<Vec<Option<SourcedTrack>>, StoreError> {
        LocalPlaylists::new(store).items(&id).await
    }

    /// Every item, in order, with the playlist's name.
    async fn all(
        store: Store,
        account: AccountId,
        id: String,
        local: bool,
    ) -> Result<(Vec<Option<SourcedTrack>>, String), StoreError> {
        let detail = store.playlist_detail(account, &id).await?;
        let Some(detail) = detail else {
            return Ok((Vec::new(), String::new()));
        };
        let name = detail.summary.playlist.name;
        if local {
            return Ok((Self::local_items(store, id).await?, name));
        }
        let items = detail
            .tracks
            .into_iter()
            .map(|item| Some(SourcedTrack::new(account, item.track)))
            .collect();
        Ok((items, name))
    }
}

impl Source for PlaylistTracks {
    type Item = PlaylistItem;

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
        if self.local.is_some() {
            return async move { Ok(Self::local_items(store, id).await?.len() as i64) }.boxed();
        }
        async move { store.count_playlist_tracks(account, &id).await }.boxed()
    }

    fn page(
        &self,
        store: Store,
        account: AccountId,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'static, Result<Vec<PlaylistItem>, StoreError>> {
        let id = self.id.clone();
        if self.local.is_some() {
            return async move {
                let items = Self::local_items(store, id).await?;
                Ok(items
                    .into_iter()
                    .enumerate()
                    .skip(offset.max(0) as usize)
                    .take(if limit < 0 {
                        usize::MAX
                    } else {
                        limit as usize
                    })
                    .map(|(position, track)| PlaylistItem {
                        position: position as i32,
                        track,
                    })
                    .collect())
            }
            .boxed();
        }
        async move {
            let tracks = store.playlist_tracks(account, &id, offset, limit).await?;
            Ok(tracks
                .into_iter()
                .map(|item| PlaylistItem {
                    position: item.position,
                    track: Some(SourcedTrack::new(account, item.track)),
                })
                .collect())
        }
        .boxed()
    }

    fn cover(&self, item: &PlaylistItem) -> Option<CoverKey> {
        let sourced = item.track.as_ref()?;
        let mut key = track_row::cover_key(&sourced.track)?;
        key.local = self.local == Some(sourced.account);
        Some(key)
    }

    fn row<'a>(
        &self,
        _account: AccountId,
        index: usize,
        item: &'a PlaylistItem,
        cover: Option<&'a Handle>,
        states: &SongStates,
    ) -> Element<'a, ListMessage> {
        let Some(sourced) = &item.track else {
            return unavailable_row(ListMessage::Remove(index));
        };
        let mut row = song_row(sourced.account, &sourced.track, states)
            .cover(cover)
            .on_press(ListMessage::Play(PlayFrom::Item(index)))
            .on_add_to_queue(ListMessage::Playback(Playback::AddToQueue(vec![
                sourced.clone(),
            ])))
            .edits(states.can_edit(sourced.account), ListMessage::Edit);
        if self.local.is_some() {
            row = row.on_remove(ListMessage::Remove(index));
        }
        row.into()
    }

    fn track_refs(
        &self,
        store: Store,
        account: AccountId,
    ) -> Option<BoxFuture<'static, Result<Vec<TrackRef>, StoreError>>> {
        let (id, local) = (self.id.clone(), self.local.is_some());
        Some(
            async move {
                let (items, _) = Self::all(store, account, id, local).await?;
                Ok(items
                    .into_iter()
                    .flatten()
                    .map(|sourced| TrackRef {
                        account: sourced.account,
                        id: sourced.track.id,
                    })
                    .collect())
            }
            .boxed(),
        )
    }

    /// The whole playlist, from `from`; songs no longer in the library are left out.
    fn play(
        &self,
        store: Store,
        account: AccountId,
        from: PlayFrom,
    ) -> Option<BoxFuture<'static, Result<Playback, StoreError>>> {
        let (id, local) = (self.id.clone(), self.local.is_some());
        Some(
            async move {
                let (items, name) = Self::all(store, account, id, local).await?;
                Ok(playlist_play(items, name, from))
            }
            .boxed(),
        )
    }
}

/// `from`'s item number counts the missing songs, which don't play.
fn playlist_play(items: Vec<Option<SourcedTrack>>, source: String, from: PlayFrom) -> Playback {
    let start = match from {
        PlayFrom::Item(index) => Some(items[..index.min(items.len())].iter().flatten().count()),
        _ => None,
    };
    let tracks: Vec<SourcedTrack> = items.into_iter().flatten().collect();
    match from {
        PlayFrom::Shuffle => Playback::Shuffle { tracks, source },
        _ => Playback::Play {
            tracks,
            start,
            source,
        },
    }
}

/// What the header of a local playlist is busy with.
enum Editing {
    None,
    Renaming(String),
    ConfirmingDelete,
}

pub struct PlaylistPage {
    id: String,
    name: String,
    account: AccountId,
    pub list: LibraryList<PlaylistTracks>,
    /// `None` for a local playlist, which isn't downloaded.
    download: Option<DownloadToggle>,
    editing: Editing,
    working: bool,
    error: Option<String>,
}

impl PlaylistPage {
    /// `local` says `account` is the local one, which owns local playlists.
    pub fn new(id: String, name: String, account: AccountId, local: bool, key: u64) -> Self {
        let download = (!local)
            .then(|| DownloadToggle::new(CollectionKind::Playlist, id.clone(), account, key));
        let source = PlaylistTracks {
            id: id.clone(),
            local: local.then_some(account),
        };
        Self {
            id,
            name,
            account,
            list: LibraryList::new(source, account, key),
            download,
            editing: Editing::None,
            working: false,
            error: None,
        }
    }

    fn is_local(&self) -> bool {
        self.download.is_none()
    }

    pub fn update(&mut self, message: Message, services: &Services) -> Task<Message> {
        let playlists = services.local_playlists.clone();
        match message {
            // The playlist's songs may have changed, and with them how many are downloaded.
            Message::List(ListMessage::Changed) => {
                let list = self
                    .list
                    .update(ListMessage::Changed, services)
                    .map(Message::List);
                match &mut self.download {
                    Some(download) => Task::batch([
                        list,
                        download
                            .update(ToggleMessage::Changed, &services.downloads)
                            .map(Message::Download),
                    ]),
                    None => list,
                }
            }
            Message::List(ListMessage::Remove(index)) => {
                let Some(position) = self.list.item(index).map(|item| item.position) else {
                    return Task::none();
                };
                if !self.is_local() || self.working {
                    return Task::none();
                }
                self.start();
                let id = self.id.clone();
                Task::perform(
                    async move { playlists.remove(&id, position).await },
                    |result| Message::Removed(result.map_err(|e| e.to_string())),
                )
            }
            Message::List(message) => self.list.update(message, services).map(Message::List),
            Message::Download(message) => match &mut self.download {
                Some(download) => download
                    .update(message, &services.downloads)
                    .map(Message::Download),
                None => Task::none(),
            },
            Message::Rename => {
                if !self.is_local() || self.working {
                    return Task::none();
                }
                self.editing = Editing::Renaming(self.name.clone());
                iced::widget::operation::focus(Id::new(RENAME_ID))
            }
            Message::NameChanged(name) => {
                if let Editing::Renaming(editing) = &mut self.editing {
                    *editing = name;
                }
                Task::none()
            }
            Message::SaveName => {
                let Editing::Renaming(name) = &self.editing else {
                    return Task::none();
                };
                let name = name.trim().to_owned();
                if name.is_empty() || self.working {
                    return Task::none();
                }
                self.start();
                let id = self.id.clone();
                Task::perform(
                    async move {
                        playlists.rename(&id, &name).await?;
                        Ok::<_, StoreError>(name)
                    },
                    |result| Message::Renamed(result.map_err(|e| e.to_string())),
                )
            }
            Message::CancelRename | Message::CancelDelete => {
                if !self.working {
                    self.editing = Editing::None;
                }
                Task::none()
            }
            Message::Renamed(result) => {
                self.working = false;
                match result {
                    Ok(name) => {
                        self.name = name;
                        self.editing = Editing::None;
                    }
                    Err(error) => self.error = Some(error),
                }
                Task::none()
            }
            Message::Delete => {
                if self.is_local() && !self.working {
                    self.editing = Editing::ConfirmingDelete;
                }
                Task::none()
            }
            Message::ConfirmDelete => {
                if !matches!(self.editing, Editing::ConfirmingDelete) || self.working {
                    return Task::none();
                }
                self.start();
                let id = self.id.clone();
                Task::perform(async move { playlists.delete(&id).await }, |result| {
                    Message::Deleted(result.map_err(|e| e.to_string()))
                })
            }
            Message::Deleted(result) | Message::Removed(result) => {
                self.working = false;
                if let Err(error) = result {
                    self.error = Some(error);
                }
                Task::none()
            }
        }
    }

    fn start(&mut self) {
        self.working = true;
        self.error = None;
    }

    pub fn subscription(&self, services: &Services) -> Subscription<Message> {
        let list = self.list.subscription(services).map(Message::List);
        match &self.download {
            Some(download) => Subscription::batch([
                list,
                download
                    .subscription(&services.store)
                    .map(Message::Download),
            ]),
            None => list,
        }
    }

    pub fn view<'a>(&'a self, states: &'a SongStates) -> Element<'a, Message> {
        let count = self
            .list
            .total()
            .map(|total| count_label(total as i64, "song", "songs"))
            .unwrap_or_default();
        let title: Element<'a, Message> = match &self.editing {
            Editing::Renaming(name) => {
                let save = (!self.working && !name.trim().is_empty()).then_some(Message::SaveName);
                row![
                    text_input("Playlist name", name)
                        .id(Id::new(RENAME_ID))
                        .on_input_maybe((!self.working).then_some(Message::NameChanged))
                        .on_submit_maybe(save.clone())
                        .size(20)
                        .padding(6),
                    button(text("Save")).on_press_maybe(save),
                    button(text("Cancel"))
                        .style(button::secondary)
                        .on_press_maybe((!self.working).then_some(Message::CancelRename)),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .into()
            }
            _ => text(&self.name).size(24).into(),
        };
        let mut header = column![title, text(count).style(muted)]
            .spacing(4)
            .padding(16);
        let mut actions = row![].spacing(8);
        if self.list.total().is_some_and(|total| total > 0) {
            actions = actions
                .push(
                    button(text("Play"))
                        .on_press(Message::List(ListMessage::Play(PlayFrom::Start))),
                )
                .push(
                    button(text("Shuffle"))
                        .style(button::secondary)
                        .on_press(Message::List(ListMessage::Play(PlayFrom::Shuffle))),
                )
                .push(
                    button(text("Add to playlist"))
                        .style(button::secondary)
                        .on_press_maybe(
                            states
                                .can_edit(self.account)
                                .then_some(Message::List(ListMessage::AddAllToPlaylist)),
                        ),
                );
        }
        if let Some(download) = &self.download {
            actions = actions.push(download.view().map(Message::Download));
        }
        if self.is_local() && matches!(self.editing, Editing::None) {
            let idle = (!self.working).then_some(());
            actions = actions
                .push(
                    button(text("Rename"))
                        .style(button::secondary)
                        .on_press_maybe(idle.map(|()| Message::Rename)),
                )
                .push(
                    button(text("Delete"))
                        .style(button::secondary)
                        .on_press_maybe(idle.map(|()| Message::Delete)),
                );
        }
        header = header.push(actions);
        if matches!(self.editing, Editing::ConfirmingDelete) {
            header = header.push(confirm_delete(&self.name, self.working));
        }
        if let Some(error) = &self.error {
            header = header.push(text(error).style(text::danger));
        }
        column![header, self.list.view(states).map(Message::List)].into()
    }
}

fn confirm_delete(name: &str, working: bool) -> Element<'_, Message> {
    container(
        row![
            text(format!("Delete {name}? Its songs stay in the library.")).width(Fill),
            button(text("Delete"))
                .style(button::danger)
                .on_press_maybe((!working).then_some(Message::ConfirmDelete)),
            button(text("Cancel"))
                .style(button::secondary)
                .on_press_maybe((!working).then_some(Message::CancelDelete)),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding(8)
    .style(container::bordered_box)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::test_store;
    use crate::screen::songs::test_track;

    fn ids(tracks: &[SourcedTrack]) -> Vec<String> {
        tracks.iter().map(|t| t.track.id.clone()).collect()
    }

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

        let source = PlaylistTracks {
            id: "p1".into(),
            local: None,
        };
        assert_eq!(source.count(store.clone(), account).await.unwrap(), 3);
        let page: Vec<_> = source
            .page(store.clone(), account, 0, 10)
            .await
            .unwrap()
            .into_iter()
            .map(|item| (item.position, item.track.unwrap().track.id))
            .collect();
        assert_eq!(
            page,
            [(0, "t2".into()), (1, "t1".into()), (2, "t2".to_string())]
        );

        let play = |from| source.play(store.clone(), account, from).unwrap();
        match play(PlayFrom::Item(2)).await.unwrap() {
            Playback::Play {
                tracks,
                start,
                source,
            } => {
                assert_eq!(ids(&tracks), ["t2", "t1", "t2"]);
                assert_eq!(start, Some(2));
                assert_eq!(source, "Mix");
            }
            other => panic!("expected a play, got {other:?}"),
        }
        assert!(matches!(
            play(PlayFrom::Start).await.unwrap(),
            Playback::Play { start: None, .. }
        ));
        assert!(matches!(
            play(PlayFrom::Shuffle).await.unwrap(),
            Playback::Shuffle { tracks, .. } if tracks.len() == 3
        ));
        let refs = source
            .track_refs(store.clone(), account)
            .unwrap()
            .await
            .unwrap();
        assert!(refs.iter().all(|r| r.account == account));
        assert_eq!(
            refs.into_iter().map(|r| r.id).collect::<Vec<_>>(),
            ["t2", "t1", "t2"]
        );
    }

    #[tokio::test]
    async fn a_local_playlist_lists_songs_of_both_sources_and_the_missing_ones() {
        let (store, jellyfin) = test_store().await;
        let local = store.local_account().await.unwrap();
        store
            .upsert_tracks(jellyfin, vec![test_track("j1", "Jelly")])
            .await
            .unwrap();
        store
            .upsert_tracks(local, vec![test_track("l1", "Local")])
            .await
            .unwrap();
        let r = |account, id: &str| TrackRef {
            account,
            id: id.into(),
        };
        let id = LocalPlaylists::new(store.clone())
            .create(
                "Mix",
                &[r(local, "l1"), r(jellyfin, "gone"), r(jellyfin, "j1")],
            )
            .await
            .unwrap();

        let source = PlaylistTracks {
            id: id.clone(),
            local: Some(local),
        };
        assert_eq!(source.count(store.clone(), local).await.unwrap(), 3);
        let page = source.page(store.clone(), local, 1, 2).await.unwrap();
        assert_eq!(
            page[0],
            PlaylistItem {
                position: 1,
                track: None
            }
        );
        assert_eq!(page[1].position, 2);
        assert_eq!(page[1].track.as_ref().unwrap().account, jellyfin);

        let local_song = source.page(store.clone(), local, 0, 1).await.unwrap();
        assert!(source.cover(&local_song[0]).unwrap().local);
        assert!(!source.cover(&page[1]).unwrap().local);

        match source
            .play(store.clone(), local, PlayFrom::Item(2))
            .unwrap()
            .await
            .unwrap()
        {
            Playback::Play {
                tracks,
                start,
                source,
            } => {
                assert_eq!(ids(&tracks), ["l1", "j1"]);
                assert_eq!(start, Some(1), "the missing song doesn't count");
                assert_eq!(source, "Mix");
            }
            other => panic!("expected a play, got {other:?}"),
        }
        let refs = source.track_refs(store, local).unwrap().await.unwrap();
        assert_eq!(refs, [r(local, "l1"), r(jellyfin, "j1")]);
    }
}
