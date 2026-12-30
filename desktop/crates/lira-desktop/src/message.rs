use std::sync::Arc;

use lira_core::downloads::DownloadedSongs;
use lira_core::favorites::FavoriteKind;
use lira_core::model::{Account, AccountId, SourcedTrack, Track, TrackRef};
use lira_core::playability::Playability;
use lira_core::playback::{PlaybackHandle, PlaybackState};
use lira_core::sync::SyncStatus;

use crate::app::Section;
use crate::content;
use crate::screen::{account, signin};
use crate::{player_bar, playlist_picker, queue_panel};

/// Everything the app reacts to. Each screen's messages arrive wrapped in its own variant.
#[derive(Debug, Clone)]
pub enum Message {
    /// The saved session, and whether to open the shell without an account when there is none.
    Restored {
        account: Result<Option<Account>, String>,
        local_only: bool,
    },
    /// Saving or clearing the local-only choice failed.
    LocalOnlySaved(Result<(), String>),
    AccountChanged(Option<Account>),
    Navigate(Section),
    Back,
    SearchInput(String),
    FocusSearch,
    SyncNow,
    SyncStatus(SyncStatus),
    DismissSyncError,
    /// A message of the content entry `.0`; it may be gone by the time one arrives.
    Content(u64, content::Message),
    /// Ctrl+Q or the window's close button: playback is shut down first.
    Quit,
    /// Playback is shut down, or took too long to.
    Exit,
    DismissNotice,
    SignIn(signin::Message),
    Account(account::Message),
    Playback(Playback),
    PlaybackChanged(PlaybackState),
    PlayabilityChanged(Playability),
    DownloadsChanged(Arc<DownloadedSongs>),
    Player(player_bar::Message),
    Queue(queue_panel::Message),
    /// The answer to [`Edit::Favorite`]; the error is in words for the user.
    FavoriteSet {
        account: AccountId,
        kind: FavoriteKind,
        id: String,
        on: bool,
        result: Result<(), String>,
    },
    Picker(playlist_picker::Message),
}

/// A change to the library, asked for by a screen, the player bar or the queue panel. The app
/// makes it: on the server for the Jellyfin account, which views offer only while online, and
/// on the device alone for the local account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    Favorite {
        account: AccountId,
        kind: FavoriteKind,
        id: String,
        on: bool,
    },
    /// Opens the playlist picker for these songs.
    AddToPlaylist(Vec<TrackRef>),
}

impl Edit {
    /// Turns the song's favourite mark over.
    pub fn toggle_favorite(account: AccountId, track: &Track) -> Self {
        Edit::Favorite {
            account,
            kind: FavoriteKind::Track,
            id: track.id.clone(),
            on: !track.is_favorite,
        }
    }

    pub fn add_to_playlist<'a>(
        account: AccountId,
        tracks: impl IntoIterator<Item = &'a Track>,
    ) -> Self {
        Edit::AddToPlaylist(
            tracks
                .into_iter()
                .map(|track| TrackRef {
                    account,
                    id: track.id.clone(),
                })
                .collect(),
        )
    }
}

/// A change to what plays, asked for by a screen, the player bar, the queue panel or a key.
#[derive(Debug, Clone, PartialEq)]
pub enum Playback {
    /// Plays `tracks` from `start` (the first song when `None`); "Next from" names them `source`.
    Play {
        tracks: Vec<SourcedTrack>,
        start: Option<usize>,
        source: String,
    },
    Shuffle {
        tracks: Vec<SourcedTrack>,
        source: String,
    },
    AddToQueue(Vec<SourcedTrack>),
    SkipTo(i64),
    TogglePlayPause,
    Next,
    Previous,
    Seek(u64),
    ToggleShuffle,
    CycleRepeat,
    Remove(i64),
    MoveAdded {
        from: usize,
        to: usize,
    },
    MoveUpcoming {
        from: usize,
        to: usize,
    },
    SetVolume(u8),
}

impl Playback {
    pub fn send(self, handle: &PlaybackHandle) {
        match self {
            Playback::Play {
                tracks,
                start,
                source,
            } => handle.play(tracks, start, source),
            Playback::Shuffle { tracks, source } => handle.shuffle(tracks, source),
            Playback::AddToQueue(tracks) => handle.add_to_queue(tracks),
            Playback::SkipTo(uid) => handle.skip_to(uid),
            Playback::TogglePlayPause => handle.toggle_play_pause(),
            Playback::Next => handle.next(),
            Playback::Previous => handle.previous(),
            Playback::Seek(ms) => handle.seek(ms),
            Playback::ToggleShuffle => handle.toggle_shuffle(),
            Playback::CycleRepeat => handle.cycle_repeat(),
            Playback::Remove(uid) => handle.remove(uid),
            Playback::MoveAdded { from, to } => handle.move_added(from, to),
            Playback::MoveUpcoming { from, to } => handle.move_upcoming(from, to),
            Playback::SetVolume(percent) => handle.set_volume(percent),
        }
    }
}
