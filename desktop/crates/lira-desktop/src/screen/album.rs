//! One album: its cover, artists and songs in disc and track order.

use iced::widget::image::Handle;
use iced::widget::{Space, button, column, container, row, scrollable, text};
use iced::{Element, Fill, Subscription, Task};
use lira_core::downloads::CollectionKind;
use lira_core::favorites::FavoriteKind;
use lira_core::model::{AccountId, SourcedTrack, Track};
use lira_core::store::Store;
use lira_core::store::library::AlbumDetail;

use crate::covers::{CoverCache, CoverKey};
use crate::library::{PlayFrom, count_label, image_key, library_changes, muted};
use crate::message::{Edit, Playback};
use crate::navigation::Page;
use crate::screen::downloads::{DownloadToggle, ToggleMessage};
use crate::services::Services;
use crate::widget::cover::{self, Covers, cover};
use crate::widget::track_row::{SongStates, song_row};

const COVER: f32 = 160.0;
const COVER_SIZE: u32 = 2 * COVER as u32;

#[derive(Debug, Clone)]
pub enum Message {
    Changed,
    /// The answer to the load numbered `.0`.
    Loaded(u64, Result<Option<AlbumDetail>, String>),
    Cover(cover::Loaded),
    Open(Page),
    Play(PlayFrom),
    /// A change to what plays; the app handles it.
    Playback(Playback),
    /// A change to the library on the server; the app handles it.
    Edit(Edit),
    Download(ToggleMessage),
}

enum Load {
    Loading,
    Loaded(AlbumDetail),
    Missing,
    Failed(String),
}

pub struct AlbumPage {
    account: AccountId,
    key: u64,
    id: String,
    load: Load,
    /// Numbers the latest load; answers to older ones are dropped.
    query: u64,
    covers: Covers,
    download: DownloadToggle,
}

impl AlbumPage {
    pub fn new(id: String, account: AccountId, key: u64) -> Self {
        Self {
            account,
            key,
            download: DownloadToggle::new(CollectionKind::Album, id.clone(), account, key),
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
        match message {
            Message::Download(message) => self
                .download
                .update(message, &services.downloads)
                .map(Message::Download),
            // The album's songs may have changed, and with them how many are downloaded.
            Message::Changed => Task::batch([
                self.apply(Message::Changed, &services.store, &services.covers),
                self.download
                    .update(ToggleMessage::Changed, &services.downloads)
                    .map(Message::Download),
            ]),
            message => self.apply(message, &services.store, &services.covers),
        }
    }

    fn apply(&mut self, message: Message, store: &Store, covers: &CoverCache) -> Task<Message> {
        match message {
            Message::Changed => {
                self.query += 1;
                let query = self.query;
                let (store, account, id) = (store.clone(), self.account, self.id.clone());
                Task::perform(
                    async move { store.album_detail(account, &id).await },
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
                    Load::Loaded(detail) => header_cover(detail).into_iter().collect(),
                    _ => Vec::new(),
                };
                self.covers.show(keys, covers).map(Message::Cover)
            }
            Message::Cover(loaded) => {
                self.covers.loaded(loaded);
                Task::none()
            }
            Message::Play(from) => match &self.load {
                Load::Loaded(detail) => {
                    Task::done(Message::Playback(album_play(self.account, detail, from)))
                }
                _ => Task::none(),
            },
            Message::Open(_) | Message::Playback(_) | Message::Edit(_) | Message::Download(_) => {
                Task::none()
            }
        }
    }

    pub fn view(&self, states: &SongStates) -> Element<'_, Message> {
        let detail = match &self.load {
            Load::Loading => return Space::new().into(),
            Load::Missing => return notice("This album is no longer in your library."),
            Load::Failed(error) => return text(error).style(text::danger).into(),
            Load::Loaded(detail) => detail,
        };
        let album = &detail.album;
        let handle: Option<&Handle> = header_cover(detail).and_then(|key| self.covers.get(&key));

        let mut artists = row![].spacing(8);
        for artist in &detail.artists {
            artists = artists.push(
                button(text(&artist.name))
                    .padding(0)
                    .style(button::text)
                    .on_press(Message::Open(Page::Artist(artist.id.clone()))),
            );
        }
        let mut facts = count_label(detail.tracks.len() as i64, "song", "songs");
        if let Some(year) = album.year {
            facts = format!("{year} · {facts}");
        }
        let editable = states.can_edit(self.account);
        let mut actions = row![
            button(text("Play")).on_press(Message::Play(PlayFrom::Start)),
            button(text("Shuffle"))
                .style(button::secondary)
                .on_press(Message::Play(PlayFrom::Shuffle)),
        ]
        .spacing(8);
        // A local album is neither a favourite nor downloaded.
        let local = states.is_local(self.account);
        if !local {
            actions = actions.push(favorite_button(
                album.is_favorite,
                editable.then(|| Message::Edit(album_favorite(self.account, detail))),
            ));
        }
        actions =
            actions.push(
                button(text("Add to playlist"))
                    .style(button::secondary)
                    .on_press_maybe((editable && !detail.tracks.is_empty()).then(|| {
                        Message::Edit(Edit::add_to_playlist(self.account, &detail.tracks))
                    })),
            );
        if !local {
            actions = actions.push(self.download.view().map(Message::Download));
        }
        let header = row![
            cover(handle, COVER, 1.0),
            column![
                text(&album.name).size(28),
                artists,
                text(facts).style(muted),
                actions,
            ]
            .spacing(6),
        ]
        .spacing(20);

        let tracks = column(detail.tracks.iter().enumerate().map(|(index, track)| {
            song_row(self.account, track, states)
                .number(display_number(track, index))
                .on_press(Message::Play(PlayFrom::Item(index)))
                .on_add_to_queue(Message::Playback(Playback::AddToQueue(vec![
                    SourcedTrack::new(self.account, track.clone()),
                ])))
                .edits(editable, Message::Edit)
                .into()
        }));
        scrollable(column![header, tracks].spacing(16).padding(16))
            .width(Fill)
            .height(Fill)
            .into()
    }

    pub fn subscription(&self, services: &Services) -> Subscription<Message> {
        let library = library_changes(("album", self.account, self.key), &services.store)
            .map(|_| Message::Changed);
        if self.account == services.local_account {
            return library;
        }
        Subscription::batch([
            library,
            self.download
                .subscription(&services.store)
                .map(Message::Download),
        ])
    }
}

/// The album's songs from `from`, named after the album in "Next from".
fn album_play(account: AccountId, detail: &AlbumDetail, from: PlayFrom) -> Playback {
    let tracks = SourcedTrack::all(account, detail.tracks.iter().cloned());
    let source = detail.album.name.clone();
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

/// Turns the album's favourite mark over.
fn album_favorite(account: AccountId, detail: &AlbumDetail) -> Edit {
    Edit::Favorite {
        account,
        kind: FavoriteKind::Album,
        id: detail.album.id.clone(),
        on: !detail.album.is_favorite,
    }
}

/// A page header's heart: filled on a favourite, disabled without a message.
pub fn favorite_button<'a, M: Clone + 'a>(on: bool, message: Option<M>) -> Element<'a, M> {
    let label = if on { "♥ Favourite" } else { "♡ Favourite" };
    button(text(label))
        .style(if on {
            button::primary
        } else {
            button::secondary
        })
        .on_press_maybe(message)
        .into()
}

fn header_cover(detail: &AlbumDetail) -> Option<CoverKey> {
    image_key(
        &detail.album.id,
        detail.album.image_tag.as_deref(),
        COVER_SIZE,
    )
}

/// The number shown before a song: its track number, else its place on the album.
fn display_number(track: &Track, index: usize) -> u32 {
    track
        .track_number
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n > 0)
        .unwrap_or(index as u32 + 1)
}

fn notice(message: &str) -> Element<'_, Message> {
    container(text(message)).center(Fill).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{test_covers, test_store};
    use crate::screen::songs::test_track;

    #[tokio::test]
    async fn an_answer_to_an_older_load_is_dropped() {
        let (store, account) = test_store().await;
        let (_dir, covers) = test_covers();
        let mut page = AlbumPage::new("a1".into(), account, 1);
        let _ = page.apply(Message::Changed, &store, &covers);
        let stale = page.query;
        let _ = page.apply(Message::Changed, &store, &covers);

        let _ = page.apply(Message::Loaded(stale, Ok(None)), &store, &covers);
        assert!(matches!(page.load, Load::Loading));
        let _ = page.apply(Message::Loaded(page.query, Ok(None)), &store, &covers);
        assert!(matches!(page.load, Load::Missing));
    }

    #[test]
    fn songs_without_a_track_number_are_numbered_by_place() {
        let mut track = test_track("t", "Song");
        track.track_number = Some(7);
        assert_eq!(display_number(&track, 0), 7);
        track.track_number = None;
        assert_eq!(display_number(&track, 3), 4);
        track.track_number = Some(0);
        assert_eq!(display_number(&track, 1), 2);
    }

    #[test]
    fn the_heart_turns_the_albums_mark_over() {
        let mut detail = AlbumDetail {
            album: crate::screen::albums::test_album("a1", "Album"),
            artists: Vec::new(),
            tracks: Vec::new(),
        };
        detail.album.is_favorite = true;
        assert_eq!(
            album_favorite(1, &detail),
            Edit::Favorite {
                account: 1,
                kind: FavoriteKind::Album,
                id: "a1".into(),
                on: false,
            }
        );
    }

    #[test]
    fn a_tap_plays_the_album_from_that_song() {
        let detail = AlbumDetail {
            album: crate::screen::albums::test_album("a1", "Album"),
            artists: Vec::new(),
            tracks: vec![test_track("t1", "One"), test_track("t2", "Two")],
        };
        assert_eq!(
            album_play(1, &detail, PlayFrom::Item(1)),
            Playback::Play {
                tracks: SourcedTrack::all(1, detail.tracks.clone()),
                start: Some(1),
                source: "Album".into(),
            }
        );
        assert_eq!(
            album_play(1, &detail, PlayFrom::Shuffle),
            Playback::Shuffle {
                tracks: SourcedTrack::all(1, detail.tracks.clone()),
                source: "Album".into(),
            }
        );
    }
}
