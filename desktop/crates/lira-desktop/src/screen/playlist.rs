//! One playlist's songs, in order.

use futures::FutureExt;
use futures::future::BoxFuture;
use iced::widget::image::Handle;
use iced::widget::{button, column, row, text};
use iced::{Element, Subscription, Task};
use lira_core::downloads::CollectionKind;
use lira_core::model::{AccountId, SourcedTrack};
use lira_core::store::library::{PlaylistDetail, PlaylistTrack};
use lira_core::store::{Store, StoreError};

use crate::covers::CoverKey;
use crate::library::{self, LIST, LibraryList, PlayFrom, Source, count_label, muted};
use crate::message::Playback;
use crate::screen::downloads::{DownloadToggle, ToggleMessage};
use crate::services::Services;
use crate::widget::track_row::{self, SongStates, song_row};

pub type ListMessage = library::Message<PlaylistTrack>;

#[derive(Debug, Clone)]
pub enum Message {
    List(ListMessage),
    Download(ToggleMessage),
}

#[derive(Debug, Clone)]
pub struct PlaylistTracks {
    pub id: String,
}

impl Source for PlaylistTracks {
    type Item = PlaylistTrack;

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
        async move { store.count_playlist_tracks(account, &id).await }.boxed()
    }

    fn page(
        &self,
        store: Store,
        account: AccountId,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'static, Result<Vec<PlaylistTrack>, StoreError>> {
        let id = self.id.clone();
        async move { store.playlist_tracks(account, &id, offset, limit).await }.boxed()
    }

    fn cover(&self, item: &PlaylistTrack) -> Option<CoverKey> {
        track_row::cover_key(&item.track)
    }

    fn row<'a>(
        &self,
        account: AccountId,
        index: usize,
        item: &'a PlaylistTrack,
        cover: Option<&'a Handle>,
        states: &SongStates,
    ) -> Element<'a, ListMessage> {
        song_row(account, &item.track, states)
            .cover(cover)
            .on_press(ListMessage::Play(PlayFrom::Item(index)))
            .on_add_to_queue(ListMessage::Playback(Playback::AddToQueue(vec![
                SourcedTrack::new(account, item.track.clone()),
            ])))
            .edits(!states.is_offline(), ListMessage::Edit)
            .into()
    }

    fn track_ids(
        &self,
        store: Store,
        account: AccountId,
    ) -> Option<BoxFuture<'static, Result<Vec<String>, StoreError>>> {
        let id = self.id.clone();
        Some(
            async move {
                let detail = store.playlist_detail(account, &id).await?;
                Ok(detail
                    .map(|detail| {
                        detail
                            .tracks
                            .into_iter()
                            .map(|item| item.track.id)
                            .collect()
                    })
                    .unwrap_or_default())
            }
            .boxed(),
        )
    }

    /// The whole playlist, from `from`.
    fn play(
        &self,
        store: Store,
        account: AccountId,
        from: PlayFrom,
    ) -> Option<BoxFuture<'static, Result<Playback, StoreError>>> {
        let id = self.id.clone();
        Some(
            async move {
                let detail = store.playlist_detail(account, &id).await?;
                Ok(playlist_play(account, detail, from))
            }
            .boxed(),
        )
    }
}

fn playlist_play(account: AccountId, detail: Option<PlaylistDetail>, from: PlayFrom) -> Playback {
    let (tracks, source) = match detail {
        Some(detail) => (
            SourcedTrack::all(account, detail.tracks.into_iter().map(|item| item.track)),
            detail.summary.playlist.name,
        ),
        None => (Vec::new(), String::new()),
    };
    match from {
        PlayFrom::Item(index) => Playback::Play {
            tracks,
            start: Some(index),
            source,
        },
        PlayFrom::Start => Playback::Play {
            tracks,
            start: None,
            source,
        },
        PlayFrom::Shuffle => Playback::Shuffle { tracks, source },
    }
}

pub struct PlaylistPage {
    name: String,
    pub list: LibraryList<PlaylistTracks>,
    download: DownloadToggle,
}

impl PlaylistPage {
    pub fn new(id: String, name: String, account: AccountId, key: u64) -> Self {
        Self {
            name,
            download: DownloadToggle::new(CollectionKind::Playlist, id.clone(), account, key),
            list: LibraryList::new(PlaylistTracks { id }, account, key),
        }
    }

    pub fn update(&mut self, message: Message, services: &Services) -> Task<Message> {
        match message {
            // The playlist's songs may have changed, and with them how many are downloaded.
            Message::List(ListMessage::Changed) => Task::batch([
                self.list
                    .update(ListMessage::Changed, services)
                    .map(Message::List),
                self.download
                    .update(ToggleMessage::Changed, &services.downloads)
                    .map(Message::Download),
            ]),
            Message::List(message) => self.list.update(message, services).map(Message::List),
            Message::Download(message) => self
                .download
                .update(message, &services.downloads)
                .map(Message::Download),
        }
    }

    pub fn subscription(&self, services: &Services) -> Subscription<Message> {
        Subscription::batch([
            self.list.subscription(services).map(Message::List),
            self.download
                .subscription(&services.store)
                .map(Message::Download),
        ])
    }

    pub fn view<'a>(&'a self, states: &'a SongStates) -> Element<'a, Message> {
        let count = self
            .list
            .total()
            .map(|total| count_label(total as i64, "song", "songs"))
            .unwrap_or_default();
        let mut header = column![text(&self.name).size(24), text(count).style(muted)]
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
                            (!states.is_offline())
                                .then_some(Message::List(ListMessage::AddAllToPlaylist)),
                        ),
                );
        }
        header = header.push(actions.push(self.download.view().map(Message::Download)));
        column![header, self.list.view(states).map(Message::List)].into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::test_store;
    use crate::screen::songs::test_track;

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

        let source = PlaylistTracks { id: "p1".into() };
        assert_eq!(source.count(store.clone(), account).await.unwrap(), 3);
        let ids: Vec<_> = source
            .page(store.clone(), account, 0, 10)
            .await
            .unwrap()
            .into_iter()
            .map(|item| item.track.id)
            .collect();
        assert_eq!(ids, ["t2", "t1", "t2"]);

        let source = PlaylistTracks { id: "p1".into() };
        let play = |from| source.play(store.clone(), account, from).unwrap();
        let ids = |tracks: &[SourcedTrack]| -> Vec<String> {
            tracks.iter().map(|t| t.track.id.clone()).collect()
        };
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
        assert_eq!(
            source
                .track_ids(store.clone(), account)
                .unwrap()
                .await
                .unwrap(),
            ["t2", "t1", "t2"]
        );
    }
}
