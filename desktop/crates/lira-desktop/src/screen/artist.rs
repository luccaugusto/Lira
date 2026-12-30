//! One artist: their albums and a first batch of their songs.

use iced::widget::{Space, column, container, row, scrollable, text};
use iced::{Element, Fill, Subscription, Task};
use lira_core::favorites::FavoriteKind;
use lira_core::model::{AccountId, SourcedTrack, Track};
use lira_core::store::Store;
use lira_core::store::library::ArtistDetail;

use crate::covers::{CoverCache, CoverKey};
use crate::library::{count_label, image_key, library_changes, muted};
use crate::message::{Edit, Playback};
use crate::navigation::Page;
use crate::screen::album::favorite_button;
use crate::screen::albums;
use crate::services::Services;
use crate::widget::cover::{self, Covers, cover};
use crate::widget::track_row::{self, SongStates, song_row};

const COVER: f32 = 120.0;
const COVER_SIZE: u32 = 2 * COVER as u32;
/// Songs listed on the page; the rest are reached through the artist's albums.
const MAX_SONGS: usize = 100;

#[derive(Debug, Clone)]
pub enum Message {
    Changed,
    /// The answer to the load numbered `.0`.
    Loaded(u64, Result<Option<ArtistDetail>, String>),
    Cover(cover::Loaded),
    Open(Page),
    /// A tap on the listed song `.0`.
    Play(usize),
    /// A change to what plays; the app handles it.
    Playback(Playback),
    /// A change to the library on the server; the app handles it.
    Edit(Edit),
}

enum Load {
    Loading,
    Loaded(ArtistDetail),
    Missing,
    Failed(String),
}

pub struct ArtistPage {
    account: AccountId,
    key: u64,
    id: String,
    load: Load,
    /// Numbers the latest load; answers to older ones are dropped.
    query: u64,
    covers: Covers,
}

impl ArtistPage {
    pub fn new(id: String, account: AccountId, key: u64) -> Self {
        Self {
            account,
            key,
            id,
            load: Load::Loading,
            query: 0,
            covers: Covers::default(),
        }
    }

    /// Shows the covers of local items.
    pub fn local_covers(mut self) -> Self {
        self.covers = Covers::local();
        self
    }

    pub fn update(&mut self, message: Message, services: &Services) -> Task<Message> {
        self.apply(message, &services.store, &services.covers)
    }

    fn apply(&mut self, message: Message, store: &Store, covers: &CoverCache) -> Task<Message> {
        match message {
            Message::Changed => {
                self.query += 1;
                let query = self.query;
                let (store, account, id) = (store.clone(), self.account, self.id.clone());
                Task::perform(
                    async move { store.artist_detail(account, &id).await },
                    move |result| Message::Loaded(query, result.map_err(|e| e.to_string())),
                )
            }
            Message::Loaded(query, _) if query != self.query => Task::none(),
            Message::Loaded(_, result) => {
                self.load = match result {
                    Ok(Some(detail)) => Load::Loaded(detail),
                    Ok(None) => Load::Missing,
                    Err(error) => Load::Failed(error),
                };
                let keys = match &self.load {
                    Load::Loaded(detail) => cover_keys(detail),
                    _ => Vec::new(),
                };
                self.covers.show(keys, covers).map(Message::Cover)
            }
            Message::Cover(loaded) => {
                self.covers.loaded(loaded);
                Task::none()
            }
            Message::Play(index) => match &self.load {
                Load::Loaded(detail) => {
                    Task::done(Message::Playback(artist_play(self.account, detail, index)))
                }
                _ => Task::none(),
            },
            Message::Open(_) | Message::Playback(_) | Message::Edit(_) => Task::none(),
        }
    }

    pub fn view(&self, states: &SongStates) -> Element<'_, Message> {
        let detail = match &self.load {
            Load::Loading => return Space::new().into(),
            Load::Missing => {
                return container(text("This artist is no longer in your library."))
                    .center(Fill)
                    .into();
            }
            Load::Failed(error) => return text(error).style(text::danger).into(),
            Load::Loaded(detail) => detail,
        };
        let artist = &detail.artist;
        let editable = states.can_edit(self.account);
        let handle = header_cover(detail).and_then(|key| self.covers.get(&key));
        let mut facts = column![
            text(&artist.name).size(28),
            text(count_label(detail.albums.len() as i64, "album", "albums")).style(muted),
        ]
        .spacing(6);
        if !states.is_local(self.account) {
            facts = facts.push(favorite_button(
                artist.is_favorite,
                editable.then(|| Message::Edit(artist_favorite(self.account, detail))),
            ));
        }
        let header = row![cover(handle, COVER, 1.0), facts].spacing(20);

        let mut content = column![header].spacing(16).padding(16);
        if !detail.albums.is_empty() {
            content = content
                .push(text("Albums").size(20))
                .push(column(detail.albums.iter().map(|album| {
                    let handle = albums::row_cover_key(album).and_then(|key| self.covers.get(&key));
                    albums::row(album, handle).map(Message::Open)
                })));
        }
        let songs = shown_tracks(detail);
        if !songs.is_empty() {
            let title = if songs.len() < detail.tracks.len() {
                format!("Songs (first {} of {})", songs.len(), detail.tracks.len())
            } else {
                "Songs".to_string()
            };
            content =
                content
                    .push(text(title).size(20))
                    .push(column(songs.iter().enumerate().map(|(index, track)| {
                        let handle =
                            track_row::cover_key(track).and_then(|key| self.covers.get(&key));
                        song_row(self.account, track, states)
                            .cover(handle)
                            .on_press(Message::Play(index))
                            .on_add_to_queue(Message::Playback(Playback::AddToQueue(vec![
                                SourcedTrack::new(self.account, track.clone()),
                            ])))
                            .edits(editable, Message::Edit)
                            .into()
                    })));
        }
        scrollable(content).width(Fill).height(Fill).into()
    }

    pub fn subscription(&self, services: &Services) -> Subscription<Message> {
        library_changes(("artist", self.account, self.key), &services.store)
            .map(|_| Message::Changed)
    }
}

fn shown_tracks(detail: &ArtistDetail) -> &[Track] {
    &detail.tracks[..detail.tracks.len().min(MAX_SONGS)]
}

/// Every song of the artist, from the tapped one, named after the artist in "Next from".
fn artist_play(account: AccountId, detail: &ArtistDetail, index: usize) -> Playback {
    Playback::Play {
        tracks: SourcedTrack::all(account, detail.tracks.iter().cloned()),
        start: Some(index),
        source: detail.artist.name.clone(),
    }
}

/// Turns the artist's favourite mark over.
fn artist_favorite(account: AccountId, detail: &ArtistDetail) -> Edit {
    Edit::Favorite {
        account,
        kind: FavoriteKind::Artist,
        id: detail.artist.id.clone(),
        on: !detail.artist.is_favorite,
    }
}

fn header_cover(detail: &ArtistDetail) -> Option<CoverKey> {
    image_key(
        &detail.artist.id,
        detail.artist.image_tag.as_deref(),
        COVER_SIZE,
    )
}

/// The covers the page shows: the artist's, each album's and each listed song's.
fn cover_keys(detail: &ArtistDetail) -> Vec<CoverKey> {
    header_cover(detail)
        .into_iter()
        .chain(detail.albums.iter().filter_map(albums::row_cover_key))
        .chain(shown_tracks(detail).iter().filter_map(track_row::cover_key))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{test_covers, test_store};
    use crate::screen::albums::test_album;
    use crate::screen::songs::test_track;
    use lira_core::model::Artist;

    #[tokio::test]
    async fn an_answer_to_an_older_load_is_dropped() {
        let (store, account) = test_store().await;
        let (_dir, covers) = test_covers();
        let mut page = ArtistPage::new("r1".into(), account, 1);
        let _ = page.apply(Message::Changed, &store, &covers);
        let stale = page.query;
        let _ = page.apply(Message::Changed, &store, &covers);

        let _ = page.apply(Message::Loaded(stale, Ok(Some(detail(1)))), &store, &covers);
        assert!(matches!(page.load, Load::Loading));
        let _ = page.apply(Message::Loaded(page.query, Ok(None)), &store, &covers);
        assert!(matches!(page.load, Load::Missing));
    }

    fn detail(tracks: usize) -> ArtistDetail {
        ArtistDetail {
            artist: Artist {
                id: "r1".into(),
                name: "Radiohead".into(),
                sort_name: "radiohead".into(),
                image_tag: Some("t".into()),
                is_favorite: false,
            },
            albums: vec![test_album("a1", "OK Computer")],
            tracks: (0..tracks)
                .map(|i| test_track(&format!("t{i}"), "Song"))
                .collect(),
        }
    }

    #[test]
    fn a_tap_plays_all_the_artists_songs_from_it() {
        let detail = detail(MAX_SONGS + 5);
        let Playback::Play {
            tracks,
            start,
            source,
        } = artist_play(1, &detail, 3)
        else {
            panic!("expected a play");
        };
        assert_eq!(tracks.len(), MAX_SONGS + 5);
        assert_eq!(start, Some(3));
        assert_eq!(source, "Radiohead");
    }

    #[test]
    fn the_heart_turns_the_artists_mark_over() {
        assert_eq!(
            artist_favorite(1, &detail(0)),
            Edit::Favorite {
                account: 1,
                kind: FavoriteKind::Artist,
                id: "r1".into(),
                on: true,
            }
        );
    }

    #[test]
    fn only_the_first_songs_are_listed() {
        assert_eq!(shown_tracks(&detail(3)).len(), 3);
        assert_eq!(shown_tracks(&detail(MAX_SONGS + 50)).len(), MAX_SONGS);
    }

    #[test]
    fn the_page_asks_for_the_covers_it_shows() {
        let keys = cover_keys(&detail(2));
        assert_eq!(keys[0], CoverKey::new("r1", "t", COVER_SIZE));
        assert_eq!(keys.len(), 1 + 1 + 2);
    }
}
