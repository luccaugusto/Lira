//! One song in a list: cover or track number, title, artists, download state, favourite heart
//! and duration. Greyed out and inert while it can't be played (offline and not downloaded).
//! Right-clicking it opens its menu.

mod context_menu;

use iced::widget::image::Handle;
use std::sync::Arc;
use std::time::Duration;

use iced::widget::{button, column, container, row, text, tooltip};
use iced::{Alignment, Color, Element, Fill, Theme};
use lira_core::downloads::DownloadedSongs;
use lira_core::model::{AccountId, Track};
use lira_core::playability::Playability;

use crate::covers::CoverKey;
use crate::message::Edit;
use crate::widget::cover::cover;

/// Every row is exactly this tall, as the virtual list needs.
pub const HEIGHT: f32 = 56.0;
const COVER: f32 = 40.0;
/// Pixel size covers are fetched at: twice the shown size, for high-density screens.
pub const COVER_SIZE: u32 = 2 * COVER as u32;
const DISABLED_ALPHA: f32 = 0.38;
const MENU_WIDTH: f32 = 180.0;

pub use lira_core::downloads::DownloadState;

/// What song rows show besides the song itself: whether it can play now and where its download
/// stands.
#[derive(Debug, Clone, Default)]
pub struct SongStates {
    pub playability: Playability,
    pub downloads: Arc<DownloadedSongs>,
}

impl SongStates {
    pub fn is_offline(&self) -> bool {
        self.playability.is_offline()
    }

    pub fn is_playable(&self, account: AccountId, track_id: &str) -> bool {
        self.playability.is_playable(account, track_id)
    }

    pub fn is_local(&self, account: AccountId) -> bool {
        self.playability.is_local(account)
    }

    /// Whether favourites and playlists of `account`'s songs can change now: always for the
    /// local account, only online for a Jellyfin one.
    pub fn can_edit(&self, account: AccountId) -> bool {
        self.is_local(account) || !self.is_offline()
    }

    pub fn download_state(&self, track_id: &str) -> Option<DownloadState> {
        self.downloads.state(track_id)
    }
}

/// A row for `track` of `account`, greyed out and marked as `states` says.
pub fn song_row<'a, M>(
    account: AccountId,
    track: &'a Track,
    states: &SongStates,
) -> TrackRow<'a, M> {
    let download_state = if states.is_local(account) {
        None
    } else {
        states.download_state(&track.id)
    };
    track_row(
        account,
        track,
        states.is_playable(account, &track.id),
        download_state,
    )
}

/// The key of a track row's cover, when the track has one.
pub fn cover_key(track: &Track) -> Option<CoverKey> {
    Some(CoverKey::new(
        track.image_item_id.as_deref()?,
        track.image_tag.as_deref()?,
        COVER_SIZE,
    ))
}

enum Heart<M> {
    /// A mark shown only on favourites.
    Mark,
    /// A button that turns the mark over; disabled without a message.
    Button(Option<M>),
}

enum Leading<'a> {
    Cover(Option<&'a Handle>),
    Number(u32),
}

pub struct TrackRow<'a, M> {
    account: AccountId,
    track: &'a Track,
    playable: bool,
    download_state: Option<DownloadState>,
    leading: Leading<'a>,
    show_artist: bool,
    on_press: Option<M>,
    on_add_to_queue: Option<M>,
    heart: Heart<M>,
    on_add_to_playlist: Option<M>,
    on_remove: Option<M>,
    /// Shows a "Local" badge, in lists that mix local and Jellyfin songs.
    badge: bool,
}

pub fn track_row<M>(
    account: AccountId,
    track: &Track,
    playable: bool,
    download_state: Option<DownloadState>,
) -> TrackRow<'_, M> {
    TrackRow {
        account,
        track,
        playable,
        download_state,
        leading: Leading::Cover(None),
        show_artist: true,
        on_press: None,
        on_add_to_queue: None,
        heart: Heart::Mark,
        on_add_to_playlist: None,
        on_remove: None,
        badge: false,
    }
}

impl<'a, M> TrackRow<'a, M> {
    /// The cover image; a placeholder shows until it is set.
    pub fn cover(mut self, handle: Option<&'a Handle>) -> Self {
        self.leading = Leading::Cover(handle);
        self
    }

    /// Shows `number` instead of the cover, as on an album's own page.
    pub fn number(mut self, number: u32) -> Self {
        self.leading = Leading::Number(number);
        self
    }

    pub fn hide_artist(mut self) -> Self {
        self.show_artist = false;
        self
    }

    /// Sent on click, if the song is playable.
    pub fn on_press(mut self, message: M) -> Self {
        self.on_press = Some(message);
        self
    }

    /// Sent by "Add to queue" in the row's menu, if the song is playable.
    pub fn on_add_to_queue(mut self, message: M) -> Self {
        self.on_add_to_queue = Some(message);
        self
    }

    /// A heart that turns the song's favourite mark over and "Add to playlist" in the row's
    /// menu, both sending `wrap`ped [`Edit`]s; the heart is disabled and the menu item gone when
    /// not `editable`.
    pub fn edits(mut self, editable: bool, wrap: impl Fn(Edit) -> M) -> Self {
        let (account, track) = (self.account, self.track);
        self.heart = Heart::Button(editable.then(|| wrap(Edit::toggle_favorite(account, track))));
        self.on_add_to_playlist = editable.then(|| wrap(Edit::add_to_playlist(account, [track])));
        self
    }

    /// Sent by "Remove" in the row's menu, playable or not.
    pub fn on_remove(mut self, message: M) -> Self {
        self.on_remove = Some(message);
        self
    }

    /// Shows the "Local" badge when `on`.
    pub fn badge(mut self, on: bool) -> Self {
        self.badge = on;
        self
    }
}

impl<'a, M: Clone + 'a> From<TrackRow<'a, M>> for Element<'a, M> {
    fn from(track_row: TrackRow<'a, M>) -> Self {
        let TrackRow {
            account: _,
            track,
            playable,
            download_state,
            leading,
            show_artist,
            on_press,
            on_add_to_queue,
            heart,
            on_add_to_playlist,
            on_remove,
            badge,
        } = track_row;
        let alpha = if playable { 1.0 } else { DISABLED_ALPHA };
        let faded = move |base: fn(&Theme) -> Color| {
            move |theme: &Theme| text::Style {
                color: Some(base(theme).scale_alpha(alpha)),
            }
        };
        let strong = |theme: &Theme| theme.palette().text;
        let muted = |theme: &Theme| theme.palette().text.scale_alpha(0.6);
        let accent = |theme: &Theme| theme.palette().primary;
        let danger = |theme: &Theme| theme.palette().danger;

        let leading: Element<'a, M> = match leading {
            Leading::Cover(handle) => cover(handle, COVER, alpha),
            Leading::Number(number) => container(text(number).style(faded(muted))).width(28).into(),
        };

        let title = text(&track.name)
            .wrapping(text::Wrapping::None)
            .style(faded(strong));
        let names: Element<'a, M> = if show_artist {
            column![
                title,
                text(&track.artist_names)
                    .size(13)
                    .wrapping(text::Wrapping::None)
                    .style(faded(muted)),
            ]
            .spacing(2)
            .into()
        } else {
            title.into()
        };

        let mut trailing = row![].spacing(8).align_y(Alignment::Center);
        if badge {
            trailing = trailing.push(local_badge(alpha));
        }
        if let Some(state) = download_state {
            let (mark, color): (&str, fn(&Theme) -> Color) = match state {
                DownloadState::Queued | DownloadState::Downloading => ("…", muted),
                DownloadState::Done => ("↓", accent),
                DownloadState::Failed => ("!", danger),
            };
            trailing = trailing.push(text(mark).style(faded(color)));
        }
        match heart {
            Heart::Mark if track.is_favorite => {
                trailing = trailing.push(text("♥").style(faded(accent)));
            }
            Heart::Mark => {}
            Heart::Button(message) => {
                let (mark, color): (&str, fn(&Theme) -> Color) = if track.is_favorite {
                    ("♥", accent)
                } else {
                    ("♡", muted)
                };
                trailing = trailing.push(
                    button(text(mark).style(faded(color)))
                        .padding([0, 4])
                        .style(button::text)
                        .on_press_maybe(message),
                );
            }
        }
        if let Some(duration) = track.duration_ms {
            trailing = trailing.push(text(format_duration(duration)).size(13).style(faded(muted)));
        }

        let names = full_text_on_hover(
            container(names).width(Fill).clip(true),
            show_artist.then_some(track.artist_names.as_str()),
            &track.name,
        );
        let content = row![leading, names, trailing]
            .spacing(12)
            .align_y(Alignment::Center);

        let row = button(content)
            .width(Fill)
            .height(HEIGHT)
            .padding([0, 12])
            .style(button::text)
            .on_press_maybe(on_press.filter(|_| playable));
        let items: Vec<(&str, M)> = on_add_to_queue
            .filter(|_| playable)
            .map(|add| ("Add to queue", add))
            .into_iter()
            .chain(on_add_to_playlist.map(|add| ("Add to playlist", add)))
            .chain(on_remove.map(|remove| ("Remove", remove)))
            .collect();
        if items.is_empty() {
            row.into()
        } else {
            context_menu::context_menu(row, menu(items))
        }
    }
}

/// A row for a song that is no longer in the library, with "Remove" in its menu.
pub fn unavailable_row<'a, M: Clone + 'a>(on_remove: M) -> Element<'a, M> {
    let muted = |theme: &Theme| text::Style {
        color: Some(theme.palette().text.scale_alpha(DISABLED_ALPHA)),
    };
    let content = row![
        cover(None, COVER, DISABLED_ALPHA),
        text("Unavailable song").style(muted).width(Fill),
    ]
    .spacing(12)
    .align_y(Alignment::Center);
    let row = button(content)
        .width(Fill)
        .height(HEIGHT)
        .padding([0, 12])
        .style(button::text);
    context_menu::context_menu(row, menu([("Remove", on_remove)]))
}

/// The "Local" mark on rows of lists that mix local and Jellyfin items.
pub fn local_badge<'a, M: 'a>(alpha: f32) -> Element<'a, M> {
    container(
        text("Local")
            .size(11)
            .style(move |theme: &Theme| text::Style {
                color: Some(theme.palette().text.scale_alpha(0.7 * alpha)),
            }),
    )
    .padding([1, 6])
    .style(|theme: &Theme| container::Style {
        border: iced::border::rounded(4)
            .width(1)
            .color(theme.palette().text.scale_alpha(0.3)),
        ..container::Style::default()
    })
    .into()
}

fn menu<'a, M: Clone + 'a>(items: impl IntoIterator<Item = (&'a str, M)>) -> Element<'a, M> {
    let items = items.into_iter().map(|(label, message)| {
        button(text(label))
            .width(Fill)
            .style(button::text)
            .on_press(message)
            .into()
    });
    container(column(items).width(MENU_WIDTH))
        .padding(4)
        .style(container::bordered_box)
        .into()
}

/// `m:ss`, or `h:mm:ss` from an hour up.
pub fn format_duration(ms: i64) -> String {
    let total = ms.max(0) / 1000;
    let (hours, minutes, seconds) = (total / 3600, total % 3600 / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Shows the untruncated `title` and `subtitle` in a tooltip while `content` is hovered, for
/// names cut off at their cell's edge.
pub fn full_text_on_hover<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    subtitle: Option<&str>,
    title: &str,
) -> Element<'a, M> {
    let mut lines = column![text(title.to_owned()).size(14)].spacing(2);
    if let Some(subtitle) = subtitle.filter(|s| !s.is_empty()) {
        lines = lines.push(text(subtitle.to_owned()).size(12));
    }
    tooltip(content, lines, tooltip::Position::Bottom)
        .padding(8)
        .delay(Duration::from_millis(500))
        .style(container::bordered_box)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(image_item_id: Option<&str>, image_tag: Option<&str>) -> Track {
        Track {
            id: "t1".into(),
            name: "Song".into(),
            album_id: None,
            album_name: None,
            artist_names: "Artist".into(),
            disc_number: None,
            track_number: None,
            duration_ms: None,
            image_item_id: image_item_id.map(Into::into),
            image_tag: image_tag.map(Into::into),
            is_favorite: false,
            date_created: None,
        }
    }

    #[test]
    fn durations_read_like_androids() {
        assert_eq!(format_duration(0), "0:00");
        assert_eq!(format_duration(65_000), "1:05");
        assert_eq!(format_duration(3_599_999), "59:59");
        assert_eq!(format_duration(3_723_000), "1:02:03");
    }

    #[test]
    fn a_track_has_a_cover_only_with_both_an_image_item_and_a_tag() {
        assert_eq!(
            cover_key(&track(Some("album1"), Some("tag1"))),
            Some(CoverKey::new("album1", "tag1", COVER_SIZE))
        );
        assert_eq!(cover_key(&track(Some("album1"), None)), None);
        assert_eq!(cover_key(&track(None, Some("tag1"))), None);
    }

    #[test]
    fn a_local_songs_edits_work_offline_and_name_its_account() {
        let states = SongStates {
            playability: Playability::new(false, Some(1), 2, []),
            ..SongStates::default()
        };
        let song = track(None, None);

        let local = song_row::<Edit>(2, &song, &states).edits(states.can_edit(2), |edit| edit);
        assert!(matches!(
            local.heart,
            Heart::Button(Some(Edit::Favorite { account: 2, .. }))
        ));
        assert_eq!(
            local.on_add_to_playlist,
            Some(Edit::AddToPlaylist(vec![lira_core::model::TrackRef {
                account: 2,
                id: "t1".into()
            }]))
        );

        let jellyfin = song_row::<Edit>(1, &song, &states).edits(states.can_edit(1), |edit| edit);
        assert!(matches!(jellyfin.heart, Heart::Button(None)));
        assert!(jellyfin.on_add_to_playlist.is_none());
    }
}
