//! The bar along the bottom of the window: the song playing now with its heart, its controls,
//! the volume and the queue toggle; and the strip above it while offline.

use iced::widget::{button, column, container, row, slider, text};
use iced::{Alignment, Element, Fill, Task};
use lira_core::favorites::FavoriteKind;
use lira_core::model::AccountId;
use lira_core::playback::PlaybackState;
use lira_core::queue::RepeatMode;

use crate::covers::{CoverCache, CoverKey};
use crate::library::muted;
use crate::message::{Edit, Playback};
use crate::widget::cover::{self, Covers, cover};
use crate::widget::track_row::format_duration;

const COVER: f32 = 56.0;
/// Pixel size the bar's cover is fetched at: twice the shown size, for high-density screens.
pub const COVER_SIZE: u32 = 2 * COVER as u32;

/// Says the app is offline; shown above the bar.
pub fn offline_strip<'a, M: 'a>() -> Element<'a, M> {
    container(
        text("Offline: only downloaded songs can play")
            .size(13)
            .style(muted),
    )
    .center_x(Fill)
    .padding(4)
    .style(container::rounded_box)
    .into()
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Handled by the app.
    Control(Playback),
    /// The seek slider is being dragged to `.0` ms.
    Seeking(f64),
    SeekReleased,
    /// Handled by the app.
    OpenAlbum(String),
    /// Handled by the app.
    ToggleQueue,
    /// Handled by the app.
    Edit(Edit),
    Cover(cover::Loaded),
}

pub struct PlayerBar {
    /// Where the seek slider is held, while it is dragged.
    seeking: Option<u64>,
    covers: Covers,
    local: AccountId,
}

impl PlayerBar {
    /// `local` is the local account, whose songs' covers come from local files.
    pub fn new(local: AccountId) -> Self {
        Self {
            seeking: None,
            covers: Covers::default(),
            local,
        }
    }

    /// Follows a new playback state: loads the cover of the song playing now.
    pub fn changed(&mut self, state: &PlaybackState, cache: &CoverCache) -> Task<Message> {
        self.covers
            .show(current_cover(state, self.local), cache)
            .map(Message::Cover)
    }

    /// Handles the bar's own messages; returns the change to what plays it asks for.
    pub fn update(&mut self, message: Message) -> Option<Playback> {
        match message {
            Message::Seeking(ms) => {
                self.seeking = Some(ms.max(0.0) as u64);
                None
            }
            Message::SeekReleased => self.seeking.take().map(Playback::Seek),
            Message::Cover(loaded) => {
                self.covers.loaded(loaded);
                None
            }
            Message::Control(playback) => Some(playback),
            Message::OpenAlbum(_) | Message::ToggleQueue | Message::Edit(_) => None,
        }
    }

    /// `favorite` is whether the song playing now is a favourite; its heart is disabled when not
    /// `editable`.
    pub fn view<'a>(
        &'a self,
        state: &'a PlaybackState,
        queue_open: bool,
        favorite: bool,
        editable: bool,
    ) -> Element<'a, Message> {
        let current = state.current().map(|entry| &entry.item.track);
        let handle = current_cover(state, self.local).and_then(|key| self.covers.get(&key));

        let song: Element<'a, Message> = match current {
            Some(track) => {
                let artists = button(text(&track.artist_names).size(13).style(muted))
                    .padding(0)
                    .style(button::text)
                    .on_press_maybe(track.album_id.clone().map(Message::OpenAlbum));
                let mut lines =
                    column![text(&track.name).wrapping(text::Wrapping::None), artists].spacing(2);
                if let Some(error) = &state.error {
                    lines = lines.push(text(error).size(12).style(text::danger));
                }
                container(lines).width(Fill).clip(true).into()
            }
            None => {
                let words = state.error.as_deref().unwrap_or("Nothing is playing.");
                container(text(words).style(muted)).width(Fill).into()
            }
        };
        let mut now = row![cover(handle, COVER, 1.0), song]
            .spacing(12)
            .align_y(Alignment::Center)
            .width(Fill);
        if let Some(entry) = state.current() {
            let track = &entry.item.track;
            let toggle = Edit::Favorite {
                account: entry.item.account,
                kind: FavoriteKind::Track,
                id: track.id.clone(),
                on: !favorite,
            };
            now = now.push(
                button(text(if favorite { "♥" } else { "♡" }))
                    .style(if favorite {
                        button::primary
                    } else {
                        button::text
                    })
                    .on_press_maybe(editable.then_some(Message::Edit(toggle))),
            );
        }

        let playing = current.is_some();
        let control = |label: &'a str, playback: Playback| {
            button(text(label))
                .style(button::text)
                .on_press_maybe(playing.then_some(Message::Control(playback)))
        };
        let toggle = |label: &'a str, on: bool, playback: Playback| {
            button(text(label).size(13))
                .style(if on { button::primary } else { button::text })
                .on_press(Message::Control(playback))
        };
        let buttons = row![
            toggle("Shuffle", state.queue.shuffle, Playback::ToggleShuffle),
            control("⏮", Playback::Previous),
            control(
                if state.paused { "▶" } else { "⏸" },
                Playback::TogglePlayPause
            ),
            control("⏭", Playback::Next),
            toggle(
                repeat_label(state.queue.repeat),
                state.queue.repeat != RepeatMode::Off,
                Playback::CycleRepeat
            ),
        ]
        .spacing(4)
        .align_y(Alignment::Center);

        let position = self.seeking.unwrap_or(state.position_ms);
        let (elapsed, total) = times(position, state.duration_ms);
        let seek: Element<'a, Message> = match state.duration_ms.filter(|_| playing) {
            Some(duration) => slider(
                0.0..=duration as f64,
                position.min(duration) as f64,
                Message::Seeking,
            )
            .on_release(Message::SeekReleased)
            .into(),
            None => slider(0.0..=1.0, 0.0, |_| Message::SeekReleased).into(),
        };
        let progress = row![
            text(elapsed).size(12).style(muted),
            seek,
            text(total).size(12).style(muted),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let middle = column![buttons, progress]
            .spacing(4)
            .align_x(Alignment::Center)
            .width(Fill);

        let volume = slider(0..=100, state.volume, |percent| {
            Message::Control(Playback::SetVolume(percent))
        })
        .width(100);
        let queue = button(text("Queue"))
            .style(if queue_open {
                button::primary
            } else {
                button::secondary
            })
            .on_press(Message::ToggleQueue);
        let side = row![text("Volume").size(12).style(muted), volume, queue]
            .spacing(8)
            .align_y(Alignment::Center);
        let side = container(side).width(Fill).align_right(Fill);

        container(
            row![now, middle, side]
                .spacing(16)
                .padding([8, 12])
                .align_y(Alignment::Center),
        )
        .style(container::bordered_box)
        .width(Fill)
        .into()
    }
}

fn current_cover(state: &PlaybackState, local: AccountId) -> Option<CoverKey> {
    let entry = &state.current()?.item;
    let (item, tag) = (
        entry.track.image_item_id.as_deref()?,
        entry.track.image_tag.as_deref()?,
    );
    Some(if entry.account == local {
        CoverKey::local(item, tag, COVER_SIZE)
    } else {
        CoverKey::new(item, tag, COVER_SIZE)
    })
}

fn repeat_label(mode: RepeatMode) -> &'static str {
    match mode {
        RepeatMode::Off => "Repeat",
        RepeatMode::All => "Repeat all",
        RepeatMode::One => "Repeat one",
    }
}

/// The elapsed and total times shown beside the seek slider.
fn times(position_ms: u64, duration_ms: Option<u64>) -> (String, String) {
    let format = |ms: u64| format_duration(i64::try_from(ms).unwrap_or(i64::MAX));
    (
        format(position_ms),
        duration_ms.map_or_else(|| "-:--".to_string(), format),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use lira_core::model::SourcedTrack;
    use lira_core::queue::PlayQueue;

    use super::*;
    use crate::screen::songs::test_track;

    const LOCAL: AccountId = 2;

    #[test]
    fn times_read_as_minutes_and_seconds() {
        assert_eq!(times(65_000, Some(200_000)), ("1:05".into(), "3:20".into()));
        assert_eq!(times(0, None), ("0:00".into(), "-:--".into()));
        assert_eq!(times(3_723_000, Some(4_000_000)).0, "1:02:03");
    }

    #[test]
    fn a_seek_happens_when_the_slider_is_let_go() {
        let mut bar = PlayerBar::new(LOCAL);
        assert_eq!(bar.update(Message::Seeking(1_000.0)), None);
        assert_eq!(bar.update(Message::Seeking(42_500.7)), None);
        assert_eq!(
            bar.update(Message::SeekReleased),
            Some(Playback::Seek(42_500))
        );
        assert_eq!(bar.update(Message::SeekReleased), None);
    }

    #[test]
    fn controls_pass_through() {
        let mut bar = PlayerBar::new(LOCAL);
        assert_eq!(
            bar.update(Message::Control(Playback::SetVolume(30))),
            Some(Playback::SetVolume(30))
        );
    }

    #[test]
    fn the_cover_is_the_playing_songs() {
        let state = PlaybackState {
            queue: Arc::new(
                PlayQueue::default().add(vec![SourcedTrack::new(1, test_track("t1", "Song"))]),
            ),
            ..PlaybackState::default()
        };
        assert_eq!(
            current_cover(&state, LOCAL),
            Some(CoverKey::new("a1", "tag", COVER_SIZE))
        );
        assert_eq!(current_cover(&PlaybackState::default(), LOCAL), None);
    }

    #[test]
    fn a_local_songs_cover_is_a_local_cover() {
        let state = PlaybackState {
            queue: Arc::new(
                PlayQueue::default().add(vec![SourcedTrack::new(LOCAL, test_track("t1", "Song"))]),
            ),
            ..PlaybackState::default()
        };
        assert_eq!(
            current_cover(&state, LOCAL),
            Some(CoverKey::local("a1", "tag", COVER_SIZE))
        );
    }

    #[test]
    fn repeat_names_its_mode() {
        assert_eq!(repeat_label(RepeatMode::One), "Repeat one");
    }
}
