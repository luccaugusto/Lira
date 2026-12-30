use std::collections::HashSet;
use std::path::PathBuf;

use crate::downloads::quality::DownloadQuality;
pub use crate::model::{AccountId, PlayReport};
use crate::model::{Album, AlbumCredit, Artist, Playlist, Track};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LibraryKind {
    Artists,
    Albums,
    Tracks,
    Playlists,
}

impl LibraryKind {
    pub const ALL: [LibraryKind; 4] = [
        LibraryKind::Artists,
        LibraryKind::Albums,
        LibraryKind::Tracks,
        LibraryKind::Playlists,
    ];
}

/// Items already mapped to rows; mapping from Jellyfin JSON lives in lira-jellyfin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteItems {
    Artists(Vec<Artist>),
    Albums(Vec<(Album, Vec<AlbumCredit>)>),
    Tracks(Vec<Track>),
    Playlists(Vec<Playlist>),
}

impl RemoteItems {
    pub fn len(&self) -> usize {
        match self {
            RemoteItems::Artists(v) => v.len(),
            RemoteItems::Albums(v) => v.len(),
            RemoteItems::Tracks(v) => v.len(),
            RemoteItems::Playlists(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePage {
    pub items: RemoteItems,
    pub total: u32,
    /// The server's clock when it answered, if it said.
    pub server_time_ms: Option<i64>,
}

/// Reads the signed-in user's music library from the server.
#[async_trait::async_trait]
pub trait LibrarySource: Send + Sync {
    /// One page of items of `kind`, in a stable order. With `changed_since_ms`, only items the server saved after it.
    /// Artists are album artists only, and `changed_since_ms` does not apply to them.
    async fn items(
        &self,
        kind: LibraryKind,
        start: u32,
        limit: u32,
        changed_since_ms: Option<i64>,
    ) -> Result<RemotePage, ServerError>;
    async fn items_by_ids(
        &self,
        kind: LibraryKind,
        ids: &[String],
    ) -> Result<RemoteItems, ServerError>;
    /// The ids of every item of `kind` in the library.
    async fn ids(&self, kind: LibraryKind) -> Result<HashSet<String>, ServerError>;
    async fn favorite_ids(&self, kind: LibraryKind) -> Result<HashSet<String>, ServerError>;
    /// The playlist's track ids in playlist order, repeats included.
    async fn playlist_track_ids(&self, playlist_id: &str) -> Result<Vec<String>, ServerError>;
}

#[async_trait::async_trait]
pub trait PlayReportServer: Send + Sync {
    async fn send(&self, report: &PlayReport) -> Result<(), ServerError>;
}

#[async_trait::async_trait]
pub trait PlayHistoryServer: Send + Sync {
    async fn mark_played(&self, track_id: &str, played_at_ms: i64) -> Result<(), ServerError>;
}

#[async_trait::async_trait]
pub trait PlaylistServer: Send + Sync {
    async fn create(&self, name: &str, track_ids: &[String]) -> Result<String, ServerError>;
    async fn add(&self, playlist_id: &str, track_ids: &[String]) -> Result<(), ServerError>;
}

#[async_trait::async_trait]
pub trait FavoriteServer: Send + Sync {
    async fn set_favorite(&self, item_id: &str, on: bool) -> Result<(), ServerError>;
}

/// Whether the signed-in account's server answers `GET /System/Info/Public` within 8 s.
#[async_trait::async_trait]
pub trait ServerReachability: Send + Sync {
    async fn check(&self) -> bool;
}

pub trait DownloadSource: Send + Sync {
    fn song_url(&self, track_id: &str, quality: DownloadQuality) -> Option<String>;
    fn cover_url(&self, item_id: &str, tag: &str) -> Option<String>;
    fn headers(&self) -> Vec<(String, String)>;
}

#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum ServerError {
    #[error("Couldn't reach the server.")]
    Unreachable,
    #[error("The server answered with HTTP {0}.")]
    Status(u16),
    #[error("{0}")]
    Other(String),
}

/// Stream headers must not contain commas (mpv splits `http-header-fields` on them): Jellyfin streams use only `X-Emby-Token`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    Stream {
        url: String,
        headers: Vec<(String, String)>,
    },
    File(PathBuf),
}

pub trait Locator: Send + Sync {
    fn locate(&self, account: AccountId, track: &Track) -> Option<Location>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayGain {
    Off,
    Track,
    Album,
}

/// Identifies one loaded entry; events carry the token of the entry they are about.
pub type EntryToken = u64;

/// Built with an `mpsc::UnboundedSender<BackendEvent>` (backend → coordinator); constructors are backend-specific.
pub trait AudioBackend: Send + 'static {
    /// Replaces what is playing. `next` is preloaded for gapless playback.
    fn load(
        &mut self,
        current: (EntryToken, Location),
        next: Option<(EntryToken, Location)>,
        start_ms: u64,
        paused: bool,
    );
    fn set_next(&mut self, next: Option<(EntryToken, Location)>);
    fn set_paused(&mut self, paused: bool);
    fn seek(&mut self, position_ms: u64);
    fn stop(&mut self);
    fn set_volume(&mut self, percent: u8);
    fn set_replay_gain(&mut self, mode: ReplayGain);
}

// The coordinator makes a fresh token for every load/set_next and ignores events whose token is not
// the current or the preloaded entry. AdvancedToNext for a next that was since replaced still moves the
// queue to the song that is actually playing (the one the token names), then recomputes `set_next`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendEvent {
    Position {
        token: EntryToken,
        position_ms: u64,
        duration_ms: Option<u64>,
    },
    Paused(bool),
    /// The backend moved on to the preloaded entry `token` by itself.
    AdvancedToNext {
        token: EntryToken,
    },
    /// Entry `token` ended and nothing was preloaded.
    Ended {
        token: EntryToken,
        position_ms: u64,
    },
    Failed {
        token: EntryToken,
        reason: String,
    },
}
