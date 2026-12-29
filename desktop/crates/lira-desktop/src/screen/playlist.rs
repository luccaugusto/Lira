//! One playlist's songs, in order.

use futures::FutureExt;
use futures::future::BoxFuture;
use iced::Element;
use iced::widget::image::Handle;
use iced::widget::{button, column, row, text};
use lira_core::model::AccountId;
use lira_core::playability::Playability;
use lira_core::store::library::{PlaylistDetail, PlaylistTrack};
use lira_core::store::{Store, StoreError};

use crate::covers::CoverKey;
use crate::library::{self, LIST, LibraryList, PlayFrom, Source, count_label, muted};
use crate::message::Playback;
use crate::widget::track_row::{self, track_row};

pub type Message = library::Message<PlaylistTrack>;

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
        index: usize,
        item: &'a PlaylistTrack,
        cover: Option<&'a Handle>,
        playability: &Playability,
    ) -> Element<'a, Message> {
        track_row(&item.track, playability.is_playable(&item.track.id), None)
            .cover(cover)
            .on_press(Message::Play(PlayFrom::Item(index)))
            .on_add_to_queue(Message::Playback(Playback::AddToQueue(vec![
                item.track.clone(),
            ])))
            .edits(!playability.is_offline(), Message::Edit)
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
                Ok(playlist_play(detail, from))
            }
            .boxed(),
        )
    }
}

fn playlist_play(detail: Option<PlaylistDetail>, from: PlayFrom) -> Playback {
    let (tracks, source) = match detail {
        Some(detail) => (
            detail.tracks.into_iter().map(|item| item.track).collect(),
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
}

impl PlaylistPage {
    pub fn new(id: String, name: String, account: AccountId, key: u64) -> Self {
        Self {
            name,
            list: LibraryList::new(PlaylistTracks { id }, account, key),
        }
    }

    pub fn view<'a>(&'a self, playability: &'a Playability) -> Element<'a, Message> {
        let count = self
            .list
            .total()
            .map(|total| count_label(total as i64, "song", "songs"))
            .unwrap_or_default();
        let mut header = column![text(&self.name).size(24), text(count).style(muted)]
            .spacing(4)
            .padding(16);
        if self.list.total().is_some_and(|total| total > 0) {
            header = header.push(
                row![
                    button(text("Play")).on_press(Message::Play(PlayFrom::Start)),
                    button(text("Shuffle"))
                        .style(button::secondary)
                        .on_press(Message::Play(PlayFrom::Shuffle)),
                    button(text("Add to playlist"))
                        .style(button::secondary)
                        .on_press_maybe(
                            (!playability.is_offline()).then_some(Message::AddAllToPlaylist)
                        ),
                ]
                .spacing(8),
            );
        }
        column![header, self.list.view(playability)].into()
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
        let ids = |tracks: &[lira_core::model::Track]| -> Vec<String> {
            tracks.iter().map(|t| t.id.clone()).collect()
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
