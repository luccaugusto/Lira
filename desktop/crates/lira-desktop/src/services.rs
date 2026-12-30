//! The long-lived services every screen talks to, built once at start.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use lira_core::clock::SystemClock;
use lira_core::connectivity::Connectivity;
use lira_core::downloads::storage::DownloadStorage;
use lira_core::downloads::transport::HttpDownloadTransport;
use lira_core::downloads::{DownloadedSongs, Downloads};
use lira_core::favorites::Favorites;
use lira_core::history::{PlayHistory, PlayHistoryUploader};
use lira_core::local::{LocalLibrary, LoftyTagReader};
use lira_core::model::{Account, AccountId, PlayReport, Track};
use lira_core::playability::{self, Playability};
use lira_core::playback::{CoordinatorDeps, PlaybackCoordinator, PlaybackHandle, PlaybackState};
use lira_core::playlists::{LocalPlaylists, PlaylistEditor};
use lira_core::report::PlayReporter;
use lira_core::server::{
    FavoriteServer, Location, Locator, PlayHistoryServer, PlayReportServer, PlaylistServer,
    ReplayGain, ServerError,
};
use lira_core::session::{AddressLookup, SessionManager, SessionServer};
use lira_core::store::Store;
use lira_core::sync::{DEFAULT_SYNC_PERIOD, LibrarySync, SyncRunner};
use lira_jellyfin::client::{DeviceInfo, JellyfinClient};
use lira_jellyfin::connect::{JellyfinReachability, ServerLookup};
use lira_jellyfin::edits::JellyfinEdits;
use lira_jellyfin::library::JellyfinLibrarySource;
use lira_jellyfin::play::JellyfinPlayServer;
use tokio::sync::{mpsc, watch};

use crate::covers::{CoverCache, CoverKey, LocalCovers};
use crate::jellyfin::{JellyfinCovers, SignedInSource};
use crate::mpv::{MpvBackend, StartError};
use crate::network::NetworkManagerMonitor;
use crate::secrets::Secrets;
use crate::widget::track_row;
use crate::{mpris, player_bar};

const VOLUME_KEY: &str = "volume";
const REPLAY_GAIN_KEY: &str = "replay_gain";
/// How long the volume must stay put before it is saved, so a slider drag is one write.
const VOLUME_SAVE_DELAY: Duration = Duration::from_millis(500);

/// Cheap-to-clone handle on the app's services.
#[derive(Clone)]
pub struct Services {
    pub store: Store,
    pub session: Arc<SessionManager>,
    pub covers: CoverCache,
    pub sync: Arc<SyncRunner>,
    library_source: Arc<SignedInSource>,
    pub client: JellyfinClient,
    /// Which songs can play right now; also whether the app is offline.
    pub playability: watch::Receiver<Playability>,
    pub downloads: Downloads,
    /// `None` when the audio backend couldn't start; `playback_error` says why.
    pub playback: Option<PlaybackHandle>,
    pub playback_error: Option<String>,
    pub favorites: Favorites,
    pub playlists: PlaylistEditor,
    pub local_playlists: LocalPlaylists,
    pub local: LocalLibrary,
    pub local_account: AccountId,
}

impl Services {
    /// Opens the database in `data_dir` and wires the services; nobody is signed in yet. The
    /// services' tasks run on the calling runtime, which must outlive them.
    pub async fn open(data_dir: &Path, secrets: Secrets) -> anyhow::Result<Self> {
        let store = Store::open(data_dir.join("lira.db")).context("opening the database")?;
        let device = DeviceInfo {
            name: hostname(),
            id: store.device_id().await?,
            version: env!("CARGO_PKG_VERSION").to_string(),
        };
        let client = JellyfinClient::new("", device, None);
        let session = Arc::new(SessionManager::new(
            store.clone(),
            Arc::new(secrets),
            Arc::new(JellyfinSession(client.clone())),
        ));
        let edits = Arc::new(SignedInEdits {
            client: client.clone(),
            account: session.account(),
        });
        let favorites = Favorites::new(store.clone(), edits.clone());
        let playlists = PlaylistEditor::new(edits, store.clone());

        let library_source = Arc::new(SignedInSource::default());
        let sync = Arc::new(SyncRunner::new(
            Arc::new(LibrarySync::new(
                store.clone(),
                library_source.clone(),
                Arc::new(SystemClock),
            )),
            DEFAULT_SYNC_PERIOD,
        ));
        {
            let (sync, source) = (sync.clone(), library_source.clone());
            session.add_sign_out_hook(Arc::new(move |_| {
                let (sync, source) = (sync.clone(), source.clone());
                Box::pin(async move {
                    sync.stop();
                    source.set(None);
                })
            }));
        }
        let network = Arc::new(NetworkManagerMonitor::start().await);
        let connectivity = Arc::new(Connectivity::spawn(
            network.as_ref(),
            Arc::new(JellyfinReachability::new(client.clone())),
            session.account(),
            sync.status(),
        ));
        let downloads = Downloads::new(
            store.clone(),
            DownloadStorage::new(data_dir.join("downloads")),
            Arc::new(client.clone()),
            Arc::new(HttpDownloadTransport::new()),
            network,
            Arc::new(SystemClock),
            session.account(),
        );
        session.add_sign_out_hook(downloads.sign_out_hook());
        let (downloaded, downloaded_rx) = watch::channel(HashSet::new());
        tokio::spawn(follow_downloaded(downloads.songs(), downloaded));
        let local_account = store.local_account().await?;
        let playability = playability::follow(
            connectivity.online(),
            downloaded_rx,
            session.account(),
            local_account,
        );

        let covers_dir = CoverCache::default_dir().unwrap_or_else(|| data_dir.join("covers"));
        let covers = CoverCache::new(
            covers_dir,
            Arc::new(JellyfinCovers::new(client.clone())),
            Some(Arc::new(DownloadedCovers({
                let downloads = downloads.clone();
                move |item: &str, tag: &str| downloads.cover_file(item, tag)
            }))),
        );

        let local = LocalLibrary::new(
            store.clone(),
            Arc::new(LoftyTagReader),
            covers.local_dir().to_path_buf(),
        )
        .await?;

        let play_server = Arc::new(SignedInPlayServer {
            client: client.clone(),
            account: session.account(),
        });
        let history = PlayHistory::new(store.clone(), play_server.clone());
        let uploader =
            PlayHistoryUploader::spawn(history.clone(), session.account(), connectivity.online());
        {
            let (connectivity, downloads) = (connectivity.clone(), downloads.clone());
            sync.on_synced(move |account| {
                connectivity.mark_reachable();
                uploader.synced(account);
                let downloads = downloads.clone();
                async move { downloads.reconcile(account).await }
            });
        }

        let locator = Arc::new(CompositeLocator {
            local_account,
            local_path: {
                let local = local.clone();
                move |id: &str| local.path(id)
            },
            songs: SongLocator {
                downloads: downloads.clone(),
                stream: StreamLocator {
                    client: client.clone(),
                    account: session.account(),
                },
                online: connectivity.online(),
            },
        });
        let playback = Playback {
            locator,
            server: play_server,
            history,
            online: connectivity.online(),
            playability: playability.clone(),
        };
        let (playback, playback_error) =
            match start_playback(&store, &session, &covers, playback).await {
                Ok(handle) => {
                    tokio::spawn(recheck_on_failure(connectivity, handle.state()));
                    (Some(handle), None)
                }
                Err(error) => {
                    tracing::error!("playback is off: {error}");
                    (None, Some(error.to_string()))
                }
            };
        let local_playlists = LocalPlaylists::new(store.clone());
        Ok(Self {
            store,
            session,
            covers,
            sync,
            library_source,
            client,
            playability,
            downloads,
            playback,
            playback_error,
            favorites,
            playlists,
            local_playlists,
            local,
            local_account,
        })
    }

    /// Scans the local folders unless a scan is running. Needs a tokio runtime.
    pub fn scan_local(&self) {
        let local = self.local.clone();
        tokio::spawn(async move {
            if let Err(error) = local.scan().await {
                tracing::warn!("couldn't scan the local folders: {error}");
            }
        });
    }

    /// Syncs `account`'s library now and then periodically. Needs a tokio runtime.
    pub fn start_sync(&self, account: &Account) {
        self.library_source.set(Some((
            account.id,
            JellyfinLibrarySource::new(self.client.clone(), account.user_id.clone()),
        )));
        self.sync.start(account.id);
    }

    /// Syncs the signed-in account's library unless a requested sync is still running. Needs a
    /// tokio runtime.
    pub fn request_sync(&self) {
        if let Some(account) = self.session.current() {
            self.sync.request(account.id);
        }
    }
}

/// What playback shares with the rest of the services.
struct Playback {
    locator: Arc<dyn Locator>,
    server: Arc<SignedInPlayServer>,
    history: PlayHistory,
    online: watch::Receiver<bool>,
    playability: watch::Receiver<Playability>,
}

async fn start_playback(
    store: &Store,
    session: &SessionManager,
    covers: &CoverCache,
    playback: Playback,
) -> Result<PlaybackHandle, StartError> {
    let (events, events_rx) = mpsc::unbounded_channel();
    let backend = MpvBackend::new(events)?;
    let reporter = PlayReporter::spawn(
        playback.server,
        playback.history,
        session.account(),
        playback.online,
        Arc::new(SystemClock),
    );
    let handle = PlaybackCoordinator::spawn(
        backend,
        events_rx,
        CoordinatorDeps {
            locator: playback.locator,
            store: store.clone(),
            reporter,
            clock: Arc::new(SystemClock),
            playability: playback.playability,
        },
    );
    let settings = PlaybackSettings::load(store).await;
    handle.set_volume(settings.volume);
    handle.set_replay_gain(settings.replay_gain);
    tokio::spawn(persist_volume(store.clone(), handle.state()));

    let covers = covers.clone();
    if let Err(error) = mpris::spawn(handle.clone(), move |track| cached_cover(&covers, track)) {
        tracing::warn!("media keys and desktop controls are off: {error:#}");
    }
    Ok(handle)
}

/// Plays songs of the signed-in account as streams from its server; nothing while signed out.
struct StreamLocator {
    client: JellyfinClient,
    account: watch::Receiver<Option<Account>>,
}

impl Locator for StreamLocator {
    fn locate(&self, account: AccountId, track: &Track) -> Option<Location> {
        if !is_signed_in(&self.account, account) {
            return None;
        }
        let url = self.client.stream_url(&track.id)?;
        let headers = self.client.stream_headers();
        (!headers.is_empty()).then_some(Location::Stream { url, headers })
    }
}

fn is_signed_in(signed_in: &watch::Receiver<Option<Account>>, account: AccountId) -> bool {
    signed_in.borrow().as_ref().is_some_and(|a| a.id == account)
}

/// Plays a song of the signed-in account from its downloaded file while that is on disk, else
/// streams it while online.
struct SongLocator {
    downloads: Downloads,
    stream: StreamLocator,
    online: watch::Receiver<bool>,
}

impl Locator for SongLocator {
    fn locate(&self, account: AccountId, track: &Track) -> Option<Location> {
        if !is_signed_in(&self.stream.account, account) {
            return None;
        }
        choose_location(
            self.downloads.local_file(&track.id),
            *self.online.borrow(),
            || self.stream.locate(account, track),
        )
    }
}

/// Plays a local song from its file, and any other through `songs`.
struct CompositeLocator<F, L> {
    local_account: AccountId,
    local_path: F,
    songs: L,
}

impl<F, L> Locator for CompositeLocator<F, L>
where
    F: Fn(&str) -> Option<PathBuf> + Send + Sync,
    L: Locator,
{
    fn locate(&self, account: AccountId, track: &Track) -> Option<Location> {
        if account == self.local_account {
            (self.local_path)(&track.id).map(Location::File)
        } else {
            self.songs.locate(account, track)
        }
    }
}

fn choose_location(
    file: Option<PathBuf>,
    online: bool,
    stream: impl FnOnce() -> Option<Location>,
) -> Option<Location> {
    match file {
        Some(file) => Some(Location::File(file)),
        None if online => stream(),
        None => None,
    }
}

/// Covers saved with downloaded songs, found by item and tag whatever size is asked for.
struct DownloadedCovers<F>(F);

impl<F> LocalCovers for DownloadedCovers<F>
where
    F: Fn(&str, &str) -> Option<PathBuf> + Send + Sync,
{
    fn find(&self, key: &CoverKey) -> Option<PathBuf> {
        (self.0)(&key.item_id, &key.tag)
    }
}

/// Keeps the ids of the downloaded songs, which decide what plays offline, in step with the
/// downloads.
async fn follow_downloaded(
    mut songs: watch::Receiver<Arc<DownloadedSongs>>,
    downloaded: watch::Sender<HashSet<String>>,
) {
    loop {
        let ids = songs.borrow_and_update().downloaded_ids();
        downloaded.send_if_modified(|current| {
            let changed = *current != ids;
            if changed {
                *current = ids;
            }
            changed
        });
        if songs.changed().await.is_err() {
            return;
        }
    }
}

/// Play reports and offline plays for whoever is signed in.
struct SignedInPlayServer {
    client: JellyfinClient,
    account: watch::Receiver<Option<Account>>,
}

impl SignedInPlayServer {
    fn server(&self) -> Result<JellyfinPlayServer, ServerError> {
        Ok(JellyfinPlayServer::new(
            self.client.clone(),
            signed_in_user(&self.account)?,
        ))
    }
}

fn signed_in_user(account: &watch::Receiver<Option<Account>>) -> Result<String, ServerError> {
    account
        .borrow()
        .as_ref()
        .map(|account| account.user_id.clone())
        .ok_or_else(|| ServerError::Other("Not signed in.".into()))
}

#[async_trait::async_trait]
impl PlayReportServer for SignedInPlayServer {
    async fn send(&self, report: &PlayReport) -> Result<(), ServerError> {
        self.server()?.send(report).await
    }
}

#[async_trait::async_trait]
impl PlayHistoryServer for SignedInPlayServer {
    async fn mark_played(&self, track_id: &str, played_at_ms: i64) -> Result<(), ServerError> {
        self.server()?.mark_played(track_id, played_at_ms).await
    }
}

/// Favourite and playlist changes for whoever is signed in.
struct SignedInEdits {
    client: JellyfinClient,
    account: watch::Receiver<Option<Account>>,
}

impl SignedInEdits {
    fn server(&self) -> Result<JellyfinEdits, ServerError> {
        Ok(JellyfinEdits::new(
            self.client.clone(),
            signed_in_user(&self.account)?,
        ))
    }
}

#[async_trait::async_trait]
impl FavoriteServer for SignedInEdits {
    async fn set_favorite(&self, item_id: &str, on: bool) -> Result<(), ServerError> {
        self.server()?.set_favorite(item_id, on).await
    }
}

#[async_trait::async_trait]
impl PlaylistServer for SignedInEdits {
    async fn create(&self, name: &str, track_ids: &[String]) -> Result<String, ServerError> {
        self.server()?.create(name, track_ids).await
    }

    async fn add(&self, playlist_id: &str, track_ids: &[String]) -> Result<(), ServerError> {
        self.server()?.add(playlist_id, track_ids).await
    }
}

/// The saved playback settings, or their defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PlaybackSettings {
    volume: u8,
    replay_gain: ReplayGain,
}

impl PlaybackSettings {
    async fn load(store: &Store) -> Self {
        Self {
            volume: parse_volume(setting(store, VOLUME_KEY).await.as_deref()),
            replay_gain: parse_replay_gain(setting(store, REPLAY_GAIN_KEY).await.as_deref()),
        }
    }
}

async fn setting(store: &Store, key: &str) -> Option<String> {
    store.get_setting(key).await.unwrap_or_else(|error| {
        tracing::warn!("couldn't read the {key} setting: {error}");
        None
    })
}

fn parse_volume(value: Option<&str>) -> u8 {
    value
        .and_then(|value| value.parse::<u8>().ok())
        .map_or(PlaybackState::default().volume, |volume| volume.min(100))
}

fn parse_replay_gain(value: Option<&str>) -> ReplayGain {
    match value {
        Some("off") => ReplayGain::Off,
        Some("track") => ReplayGain::Track,
        _ => ReplayGain::Album,
    }
}

/// A song that fails to load may mean the server went away: checks it, so playback can carry on
/// with downloaded songs if it did.
async fn recheck_on_failure(
    connectivity: Arc<Connectivity>,
    mut state: watch::Receiver<PlaybackState>,
) {
    let mut failed = state.borrow_and_update().error.is_some();
    while state.changed().await.is_ok() {
        let now = state.borrow_and_update().error.is_some();
        if now && !failed {
            connectivity.recheck();
        }
        failed = now;
    }
}

/// Saves the volume whenever it settles on a new value, wherever the change came from.
async fn persist_volume(store: Store, mut state: watch::Receiver<PlaybackState>) {
    let mut saved = state.borrow_and_update().volume;
    while state.changed().await.is_ok() {
        if state.borrow_and_update().volume == saved {
            continue;
        }
        tokio::time::sleep(VOLUME_SAVE_DELAY).await;
        let volume = state.borrow_and_update().volume;
        if let Err(error) = store.set_setting(VOLUME_KEY, &volume.to_string()).await {
            tracing::warn!("couldn't save the volume: {error}");
        }
        saved = volume;
    }
}

/// The song's cover file if one is cached on disk already, or a local cover; never fetches.
fn cached_cover(covers: &CoverCache, track: &Track) -> Option<PathBuf> {
    let (item, tag) = (track.image_item_id.as_deref()?, track.image_tag.as_deref()?);
    [player_bar::COVER_SIZE, track_row::COVER_SIZE]
        .into_iter()
        .map(|size| covers.path(&CoverKey::new(item, tag, size)))
        .find(|path| path.is_file())
        // A local tag is the hash of the image's bytes, so it can't name another image.
        .or_else(|| covers.local_file(tag))
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Linux".to_string())
}

struct JellyfinSession(JellyfinClient);

#[async_trait::async_trait]
impl SessionServer for JellyfinSession {
    async fn find_server(&self, input: &str) -> AddressLookup {
        match self.0.find_server(input).await {
            ServerLookup::Found(info) => AddressLookup::Found {
                server_id: info.id,
                url: info.url,
            },
            ServerLookup::InvalidAddress => AddressLookup::InvalidAddress,
            ServerLookup::NotFound => AddressLookup::NotFound,
        }
    }

    async fn sign_out(&self) {
        self.0.sign_out().await;
    }

    fn set_session(&self, base_url: &str, token: Option<String>) {
        self.0.set_base_url(base_url);
        self.0.set_token(token);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{test_covers, test_store};
    use crate::screen::songs::test_track;

    fn client(token: Option<&str>) -> JellyfinClient {
        let device = DeviceInfo {
            name: "box".into(),
            id: "dev".into(),
            version: "0".into(),
        };
        JellyfinClient::new("http://server", device, token.map(Into::into))
    }

    const SIGNED_IN: AccountId = 1;

    fn stream_locator(token: Option<&str>, signed_in: Option<AccountId>) -> StreamLocator {
        let account = signed_in.map(|id| Account {
            id,
            kind: lira_core::model::AccountKind::Jellyfin,
            server_id: "server".into(),
            server_url: "http://server".into(),
            server_name: "Server".into(),
            user_id: "user".into(),
            user_name: "User".into(),
        });
        StreamLocator {
            client: client(token),
            account: watch::channel(account).1,
        }
    }

    #[test]
    fn streams_carry_the_token_only_in_one_header() {
        let locator = stream_locator(Some("tok"), Some(SIGNED_IN));
        let Some(Location::Stream { url, headers }) =
            locator.locate(SIGNED_IN, &test_track("t1", "Song"))
        else {
            panic!("expected a stream");
        };
        assert_eq!(url, "http://server/Audio/t1/stream?static=true");
        assert_eq!(headers, [("X-Emby-Token".to_string(), "tok".to_string())]);
        assert!(!headers.iter().any(|(_, value)| value.contains(',')));
    }

    #[test]
    fn nothing_plays_while_signed_out() {
        let locator = stream_locator(None, None);
        assert!(
            locator
                .locate(SIGNED_IN, &test_track("t1", "Song"))
                .is_none()
        );
    }

    #[test]
    fn songs_of_another_account_dont_stream() {
        let locator = stream_locator(Some("tok"), Some(SIGNED_IN));
        assert!(
            locator
                .locate(SIGNED_IN + 1, &test_track("t1", "Song"))
                .is_none()
        );
    }

    const LOCAL: AccountId = 2;

    fn composite(
        signed_in: Option<AccountId>,
    ) -> CompositeLocator<impl Fn(&str) -> Option<PathBuf> + Send + Sync, StreamLocator> {
        CompositeLocator {
            local_account: LOCAL,
            local_path: |id: &str| (id == "l1").then(|| PathBuf::from("/music/song.flac")),
            songs: stream_locator(Some("tok"), signed_in),
        }
    }

    #[test]
    fn a_local_song_plays_from_its_file() {
        let location = composite(Some(SIGNED_IN)).locate(LOCAL, &test_track("l1", "Song"));
        assert!(
            matches!(location, Some(Location::File(path)) if path == Path::new("/music/song.flac"))
        );
    }

    #[test]
    fn a_local_song_without_a_file_doesnt_play() {
        assert!(
            composite(Some(SIGNED_IN))
                .locate(LOCAL, &test_track("gone", "Song"))
                .is_none()
        );
    }

    #[test]
    fn other_songs_go_to_the_song_locator() {
        let locator = composite(Some(SIGNED_IN));
        assert!(matches!(
            locator.locate(SIGNED_IN, &test_track("t1", "Song")),
            Some(Location::Stream { .. })
        ));
        assert!(
            locator
                .locate(SIGNED_IN + 5, &test_track("t1", "Song"))
                .is_none()
        );
        assert!(
            composite(None)
                .locate(SIGNED_IN, &test_track("t1", "Song"))
                .is_none()
        );
    }

    fn stream() -> Option<Location> {
        Some(Location::Stream {
            url: "http://server/Audio/t1/stream?static=true".into(),
            headers: Vec::new(),
        })
    }

    #[test]
    fn a_downloaded_file_plays_before_the_stream_online_or_not() {
        let file = PathBuf::from("/downloads/1/t1.orig");
        for online in [true, false] {
            let location = choose_location(Some(file.clone()), online, || {
                panic!("the stream isn't asked for")
            });
            assert!(matches!(location, Some(Location::File(path)) if path == file));
        }
    }

    #[test]
    fn a_song_without_a_file_streams_only_while_online() {
        assert!(matches!(
            choose_location(None, true, stream),
            Some(Location::Stream { .. })
        ));
        assert!(choose_location(None, false, stream).is_none());
        assert!(choose_location(None, true, || None).is_none());
    }

    #[test]
    fn downloaded_covers_are_found_by_item_and_tag_at_any_size() {
        let covers = DownloadedCovers(|item: &str, tag: &str| {
            (item == "a1" && tag == "t1").then(|| PathBuf::from("/downloads/1/covers/a1-t1.jpg"))
        });
        for size in [80, 300] {
            assert_eq!(
                covers.find(&CoverKey::new("a1", "t1", size)),
                Some(PathBuf::from("/downloads/1/covers/a1-t1.jpg"))
            );
        }
        assert_eq!(covers.find(&CoverKey::new("a1", "t2", 80)), None);
    }

    #[tokio::test]
    async fn the_downloaded_ids_follow_the_downloads() {
        let (songs_tx, songs_rx) = watch::channel(Arc::new(DownloadedSongs::default()));
        let (downloaded_tx, mut downloaded_rx) =
            watch::channel(HashSet::from(["stale".to_string()]));
        tokio::spawn(follow_downloaded(songs_rx, downloaded_tx));

        downloaded_rx.changed().await.unwrap();
        assert!(downloaded_rx.borrow_and_update().is_empty());
        drop(songs_tx);
    }

    #[test]
    fn settings_fall_back_to_full_volume_and_album_gain() {
        assert_eq!(parse_volume(None), 100);
        assert_eq!(parse_volume(Some("35")), 35);
        assert_eq!(parse_volume(Some("250")), 100);
        assert_eq!(parse_volume(Some("loud")), 100);
        assert_eq!(parse_replay_gain(None), ReplayGain::Album);
        assert_eq!(parse_replay_gain(Some("off")), ReplayGain::Off);
        assert_eq!(parse_replay_gain(Some("track")), ReplayGain::Track);
    }

    #[tokio::test]
    async fn a_settled_volume_is_saved_and_loaded_back() {
        let (store, _) = test_store().await;
        let (tx, rx) = watch::channel(PlaybackState::default());
        tokio::spawn(persist_volume(store.clone(), rx));
        // Let the task take its starting volume before the changes arrive.
        tokio::task::yield_now().await;
        for volume in [80, 60, 45] {
            tx.send_modify(|state| state.volume = volume);
        }

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while store.get_setting(VOLUME_KEY).await.unwrap().as_deref() != Some("45") {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the volume was not saved"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(PlaybackSettings::load(&store).await.volume, 45);
    }

    #[test]
    fn only_a_cover_already_on_disk_is_given() {
        let (_dir, covers) = test_covers();
        let track = test_track("t1", "Song");
        assert_eq!(cached_cover(&covers, &track), None);

        let key = CoverKey::new("a1", "tag", track_row::COVER_SIZE);
        std::fs::create_dir_all(covers.path(&key).parent().unwrap()).unwrap();
        std::fs::write(covers.path(&key), b"jpeg").unwrap();
        assert_eq!(cached_cover(&covers, &track), Some(covers.path(&key)));
    }

    #[test]
    fn a_local_cover_is_given_by_its_tag() {
        let (_dir, covers) = test_covers();
        let track = test_track("t1", "Song");
        std::fs::create_dir_all(covers.local_dir()).unwrap();
        let file = covers.local_dir().join("tag.jpg");
        std::fs::write(&file, b"jpeg").unwrap();
        assert_eq!(cached_cover(&covers, &track), Some(file));
    }
}
