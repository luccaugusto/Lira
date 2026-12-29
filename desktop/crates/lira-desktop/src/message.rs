use lira_core::model::{Account, Track};
use lira_core::playability::Playability;
use lira_core::playback::{PlaybackHandle, PlaybackState};
use lira_core::sync::SyncStatus;

use crate::app::Section;
use crate::content;
use crate::screen::{account, signin};
use crate::{player_bar, queue_panel};

/// Everything the app reacts to. Each screen's messages arrive wrapped in its own variant.
#[derive(Debug, Clone)]
pub enum Message {
    Restored(Result<Option<Account>, String>),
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
    Player(player_bar::Message),
    Queue(queue_panel::Message),
}

/// A change to what plays, asked for by a screen, the player bar, the queue panel or a key.
#[derive(Debug, Clone, PartialEq)]
pub enum Playback {
    /// Plays `tracks` from `start` (the first song when `None`); "Next from" names them `source`.
    Play {
        tracks: Vec<Track>,
        start: Option<usize>,
        source: String,
    },
    Shuffle {
        tracks: Vec<Track>,
        source: String,
    },
    AddToQueue(Vec<Track>),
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
