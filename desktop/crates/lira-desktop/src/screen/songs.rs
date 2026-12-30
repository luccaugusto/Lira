//! Every song, as a list.

use futures::FutureExt;
use futures::future::BoxFuture;
use iced::Element;
use iced::widget::image::Handle;
use lira_core::model::{AccountId, SourcedTrack, Track};
use lira_core::store::library::ListFilter;
use lira_core::store::{Store, StoreError};

use crate::covers::CoverKey;
use crate::library::{self, LIST, LibraryList, PlayFrom, Source};
use crate::message::Playback;
use crate::widget::track_row::{self, SongStates, song_row};

/// How many songs a tap on a song queues: that one and the ones after it.
pub const SONGS_TO_QUEUE: i64 = 500;

pub type Message = library::Message<Track>;
pub type Screen = LibraryList<Songs>;

#[derive(Debug, Clone, Copy, Default)]
pub struct Songs {
    pub filter: ListFilter,
}

impl Source for Songs {
    type Item = Track;

    fn layout(&self) -> crate::widget::virtual_list::Layout {
        LIST
    }

    fn empty(&self) -> &'static str {
        "No songs yet."
    }

    fn count(
        &self,
        store: Store,
        account: AccountId,
    ) -> BoxFuture<'static, Result<i64, StoreError>> {
        let filter = self.filter;
        async move { store.count_tracks(account, filter).await }.boxed()
    }

    fn page(
        &self,
        store: Store,
        account: AccountId,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'static, Result<Vec<Track>, StoreError>> {
        let filter = self.filter;
        async move { store.tracks(account, filter, offset, limit).await }.boxed()
    }

    fn cover(&self, track: &Track) -> Option<CoverKey> {
        track_row::cover_key(track)
    }

    fn row<'a>(
        &self,
        account: AccountId,
        index: usize,
        track: &'a Track,
        cover: Option<&'a Handle>,
        states: &SongStates,
    ) -> Element<'a, Message> {
        song_row(account, track, states)
            .cover(cover)
            .on_press(Message::Play(PlayFrom::Item(index)))
            .on_add_to_queue(Message::Playback(Playback::AddToQueue(vec![
                SourcedTrack::new(account, track.clone()),
            ])))
            .edits(!states.is_offline(), Message::Edit)
            .into()
    }

    fn downloaded_only(&self) -> Option<bool> {
        Some(self.filter.downloaded_only)
    }

    fn set_downloaded_only(&mut self, on: bool) {
        self.filter.downloaded_only = on;
    }

    /// A tap plays that song and the ones after it, up to [`SONGS_TO_QUEUE`].
    fn play(
        &self,
        store: Store,
        account: AccountId,
        from: PlayFrom,
    ) -> Option<BoxFuture<'static, Result<Playback, StoreError>>> {
        let PlayFrom::Item(index) = from else {
            return None;
        };
        let filter = self.filter;
        let source = if filter.favorites_only {
            "Favourites"
        } else {
            "Songs"
        };
        Some(
            async move {
                let tracks = store
                    .tracks(account, filter, index as i64, SONGS_TO_QUEUE)
                    .await?;
                Ok(Playback::Play {
                    tracks: SourcedTrack::all(account, tracks),
                    start: Some(0),
                    source: source.to_string(),
                })
            }
            .boxed(),
        )
    }
}

#[cfg(test)]
pub fn test_track(id: &str, name: &str) -> Track {
    Track {
        id: id.into(),
        name: name.into(),
        album_id: Some("a1".into()),
        album_name: Some("Album".into()),
        artist_names: "Artist".into(),
        disc_number: Some(1),
        track_number: Some(1),
        duration_ms: Some(60_000),
        image_item_id: Some("a1".into()),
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
    fn a_song_uses_its_own_cover() {
        assert_eq!(
            Songs::default().cover(&test_track("t1", "Song")),
            Some(CoverKey::new("a1", "tag", track_row::COVER_SIZE))
        );
    }

    #[tokio::test]
    async fn pages_are_cut_at_the_offset_and_limit() {
        let (store, account) = test_store().await;
        store
            .upsert_tracks(
                account,
                vec![
                    test_track("t3", "C"),
                    test_track("t1", "A"),
                    test_track("t2", "B"),
                ],
            )
            .await
            .unwrap();
        let source = Songs::default();
        assert_eq!(source.count(store.clone(), account).await.unwrap(), 3);
        let page = source.page(store, account, 1, 1).await.unwrap();
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].id, "t2");
    }

    #[tokio::test]
    async fn a_tap_plays_that_song_and_the_next_499() {
        let (store, account) = test_store().await;
        let tracks: Vec<Track> = (0..600)
            .map(|i| test_track(&format!("t{i:03}"), &format!("Song {i:03}")))
            .collect();
        store.upsert_tracks(account, tracks).await.unwrap();

        let play = Songs::default()
            .play(store, account, PlayFrom::Item(10))
            .unwrap()
            .await
            .unwrap();
        let Playback::Play {
            tracks,
            start,
            source,
        } = play
        else {
            panic!("expected a play");
        };
        assert_eq!(tracks.len(), 500);
        assert_eq!(tracks[0].track.id, "t010");
        assert_eq!(tracks[499].track.id, "t509");
        assert_eq!(start, Some(0));
        assert_eq!(source, "Songs");
    }

    #[tokio::test]
    async fn favourites_play_under_their_own_name_and_only_from_a_song() {
        let (store, account) = test_store().await;
        let mut track = test_track("t1", "Song");
        track.is_favorite = true;
        store.upsert_tracks(account, vec![track]).await.unwrap();
        let favourites = Songs {
            filter: ListFilter {
                favorites_only: true,
                downloaded_only: false,
            },
        };

        assert!(
            favourites
                .play(store.clone(), account, PlayFrom::Start)
                .is_none()
        );
        let play = favourites
            .play(store, account, PlayFrom::Item(0))
            .unwrap()
            .await
            .unwrap();
        assert!(matches!(play, Playback::Play { source, .. } if source == "Favourites"));
    }
}
