//! Exposes playback on the session bus as an MPRIS media player, for media keys, desktop widgets
//! and `playerctl`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Context;
use lira_core::model::Track;
use lira_core::playback::{PlaybackHandle, PlaybackState};
use lira_core::queue::RepeatMode;
use mpris_server::zbus::{self, fdo};
use mpris_server::{
    LoopStatus, Metadata, PlaybackRate, PlaybackStatus, PlayerInterface, Property, RootInterface,
    Server, Signal, Time, TrackId, Volume,
};
use tokio::sync::watch;

const BUS_NAME_SUFFIX: &str = "lira";
const IDENTITY: &str = "Lira";
const DESKTOP_ENTRY: &str = "dev.lira.Lira";

/// A position this far from where normal playback would have put it counts as a seek.
const SEEK_TOLERANCE_MS: u64 = 1500;

type Art = dyn Fn(&Track) -> Option<PathBuf> + Send + Sync;

/// Registers `org.mpris.MediaPlayer2.lira` on the session bus and keeps it in step with
/// `handle` on a thread of its own. `art` gives the cached cover file of a song, when there is one.
/// Returns once the bus name is taken, or why it could not be.
pub fn spawn(
    handle: PlaybackHandle,
    art: impl Fn(&Track) -> Option<PathBuf> + Send + Sync + 'static,
) -> anyhow::Result<()> {
    let art: Arc<Art> = Arc::new(art);
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("mpris".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::Error::from(e)));
                    return;
                }
            };
            runtime.block_on(run(handle, art, ready_tx));
        })
        .context("starting the MPRIS thread")?;
    ready_rx
        .recv()
        .context("the MPRIS thread stopped before it started")?
}

async fn run(
    handle: PlaybackHandle,
    art: Arc<Art>,
    ready: std::sync::mpsc::Sender<anyhow::Result<()>>,
) {
    let player = LiraPlayer {
        handle: handle.clone(),
        art: art.clone(),
    };
    let server = match Server::new(BUS_NAME_SUFFIX, player).await {
        Ok(server) => server,
        Err(e) => {
            let _ = ready.send(Err(
                anyhow::Error::from(e).context("registering on the session bus")
            ));
            return;
        }
    };
    let _ = ready.send(Ok(()));
    publish_changes(&server, handle.state(), &art).await;
}

async fn publish_changes(
    server: &Server<LiraPlayer>,
    mut state: watch::Receiver<PlaybackState>,
    art: &Arc<Art>,
) {
    let (mut view, mut clock) = {
        let current = state.borrow_and_update();
        (
            View::of(&current, art.as_ref()),
            PositionClock::new(&current),
        )
    };
    loop {
        if state.changed().await.is_err() {
            return;
        }
        let (next, seeked) = {
            let current = state.borrow_and_update();
            let seeked = clock.update(&current);
            (View::of(&current, art.as_ref()), seeked)
        };
        let properties = next.changes_from(&view);
        view = next;
        if !properties.is_empty()
            && let Err(e) = server.properties_changed(properties).await
        {
            tracing::warn!("MPRIS properties update failed: {e}");
        }
        if let Some(position_ms) = seeked
            && let Err(e) = server
                .emit(Signal::Seeked {
                    position: micros(position_ms),
                })
                .await
        {
            tracing::warn!("MPRIS Seeked signal failed: {e}");
        }
    }
}

struct LiraPlayer {
    handle: PlaybackHandle,
    art: Arc<Art>,
}

impl LiraPlayer {
    fn state(&self) -> PlaybackState {
        self.handle.state().borrow().clone()
    }
}

impl RootInterface for LiraPlayer {
    async fn raise(&self) -> fdo::Result<()> {
        Ok(())
    }

    async fn quit(&self) -> fdo::Result<()> {
        Ok(())
    }

    async fn can_quit(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn fullscreen(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn set_fullscreen(&self, _fullscreen: bool) -> zbus::Result<()> {
        Ok(())
    }

    async fn can_set_fullscreen(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn can_raise(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn has_track_list(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn identity(&self) -> fdo::Result<String> {
        Ok(IDENTITY.into())
    }

    async fn desktop_entry(&self) -> fdo::Result<String> {
        Ok(DESKTOP_ENTRY.into())
    }

    async fn supported_uri_schemes(&self) -> fdo::Result<Vec<String>> {
        Ok(Vec::new())
    }

    async fn supported_mime_types(&self) -> fdo::Result<Vec<String>> {
        Ok(Vec::new())
    }
}

impl PlayerInterface for LiraPlayer {
    async fn next(&self) -> fdo::Result<()> {
        self.handle.next();
        Ok(())
    }

    async fn previous(&self) -> fdo::Result<()> {
        self.handle.previous();
        Ok(())
    }

    async fn pause(&self) -> fdo::Result<()> {
        if !self.state().paused {
            self.handle.toggle_play_pause();
            self.handle.settled().await;
        }
        Ok(())
    }

    async fn play_pause(&self) -> fdo::Result<()> {
        self.handle.toggle_play_pause();
        self.handle.settled().await;
        Ok(())
    }

    async fn stop(&self) -> fdo::Result<()> {
        self.pause().await
    }

    async fn play(&self) -> fdo::Result<()> {
        if self.state().paused {
            self.handle.toggle_play_pause();
            self.handle.settled().await;
        }
        Ok(())
    }

    async fn seek(&self, offset: Time) -> fdo::Result<()> {
        let state = self.state();
        if state.current().is_none() {
            return Ok(());
        }
        match seek_action(state.position_ms, state.duration_ms, offset.as_micros()) {
            SeekAction::Next => self.handle.next(),
            SeekAction::To(ms) => self.handle.seek(ms),
        }
        Ok(())
    }

    async fn set_position(&self, track_id: TrackId, position: Time) -> fdo::Result<()> {
        let state = self.state();
        let is_current = state
            .current()
            .is_some_and(|entry| track_object_path(entry.uid) == track_id.as_str());
        let within_song = state
            .duration_ms
            .is_none_or(|duration| position.as_millis() <= duration as i64);
        if is_current && !position.is_negative() && within_song {
            self.handle.seek(position.as_millis() as u64);
        }
        Ok(())
    }

    async fn open_uri(&self, _uri: String) -> fdo::Result<()> {
        Ok(())
    }

    async fn playback_status(&self) -> fdo::Result<PlaybackStatus> {
        Ok(playback_status(&self.state()))
    }

    async fn loop_status(&self) -> fdo::Result<LoopStatus> {
        Ok(loop_status(self.state().queue.repeat))
    }

    async fn set_loop_status(&self, loop_status: LoopStatus) -> zbus::Result<()> {
        let from = self.state().queue.repeat;
        for _ in 0..repeat_steps(from, repeat_mode(loop_status)) {
            self.handle.cycle_repeat();
        }
        self.handle.settled().await;
        Ok(())
    }

    async fn rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(1.0)
    }

    async fn set_rate(&self, _rate: PlaybackRate) -> zbus::Result<()> {
        Ok(())
    }

    async fn shuffle(&self) -> fdo::Result<bool> {
        Ok(self.state().queue.shuffle)
    }

    async fn set_shuffle(&self, shuffle: bool) -> zbus::Result<()> {
        if self.state().queue.shuffle != shuffle {
            self.handle.toggle_shuffle();
            self.handle.settled().await;
        }
        Ok(())
    }

    async fn metadata(&self) -> fdo::Result<Metadata> {
        Ok(metadata(&self.state(), self.art.as_ref()))
    }

    async fn volume(&self) -> fdo::Result<Volume> {
        Ok(volume(&self.state()))
    }

    async fn set_volume(&self, volume: Volume) -> zbus::Result<()> {
        let volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            return Ok(());
        };
        self.handle.set_volume((volume * 100.0).round() as u8);
        self.handle.settled().await;
        Ok(())
    }

    async fn position(&self) -> fdo::Result<Time> {
        Ok(micros(self.state().position_ms))
    }

    async fn minimum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(1.0)
    }

    async fn maximum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(1.0)
    }

    async fn can_go_next(&self) -> fdo::Result<bool> {
        Ok(self.state().current().is_some())
    }

    async fn can_go_previous(&self) -> fdo::Result<bool> {
        Ok(self.state().current().is_some())
    }

    async fn can_play(&self) -> fdo::Result<bool> {
        Ok(self.state().current().is_some())
    }

    async fn can_pause(&self) -> fdo::Result<bool> {
        Ok(self.state().current().is_some())
    }

    async fn can_seek(&self) -> fdo::Result<bool> {
        Ok(self.state().current().is_some())
    }

    async fn can_control(&self) -> fdo::Result<bool> {
        Ok(true)
    }
}

/// The properties MPRIS clients are told about; a change in any of them is a `PropertiesChanged`.
#[derive(Debug, Clone, PartialEq)]
struct View {
    status: PlaybackStatus,
    loop_status: LoopStatus,
    shuffle: bool,
    metadata: Metadata,
    volume: Volume,
    has_current: bool,
}

impl View {
    fn of(state: &PlaybackState, art: &Art) -> Self {
        Self {
            status: playback_status(state),
            loop_status: loop_status(state.queue.repeat),
            shuffle: state.queue.shuffle,
            metadata: metadata(state, art),
            volume: volume(state),
            has_current: state.current().is_some(),
        }
    }

    fn changes_from(&self, before: &View) -> Vec<Property> {
        let mut changed = Vec::new();
        if self.status != before.status {
            changed.push(Property::PlaybackStatus(self.status));
        }
        if self.loop_status != before.loop_status {
            changed.push(Property::LoopStatus(self.loop_status));
        }
        if self.shuffle != before.shuffle {
            changed.push(Property::Shuffle(self.shuffle));
        }
        if self.metadata != before.metadata {
            changed.push(Property::Metadata(self.metadata.clone()));
        }
        if self.volume != before.volume {
            changed.push(Property::Volume(self.volume));
        }
        if self.has_current != before.has_current {
            let on = self.has_current;
            changed.extend([
                Property::CanGoNext(on),
                Property::CanGoPrevious(on),
                Property::CanPlay(on),
                Property::CanPause(on),
                Property::CanSeek(on),
            ]);
        }
        changed
    }
}

/// Follows the playback position to tell a seek from playback moving on by itself.
struct PositionClock {
    uid: Option<i64>,
    position_ms: u64,
    paused: bool,
    at: Instant,
}

impl PositionClock {
    fn new(state: &PlaybackState) -> Self {
        Self {
            uid: state.current().map(|e| e.uid),
            position_ms: state.position_ms,
            paused: state.paused,
            at: Instant::now(),
        }
    }

    /// The new position when `state` jumped there rather than played there.
    fn update(&mut self, state: &PlaybackState) -> Option<u64> {
        let uid = state.current().map(|e| e.uid);
        let elapsed_ms = self.at.elapsed().as_millis() as u64;
        let seeked = uid.is_some()
            && uid == self.uid
            && is_seek(self.position_ms, elapsed_ms, self.paused, state.position_ms);
        *self = Self::new(state);
        seeked.then_some(state.position_ms)
    }
}

/// Whether going from `previous_ms` to `now_ms` after `elapsed_ms` is more than playing on.
fn is_seek(previous_ms: u64, elapsed_ms: u64, paused: bool, now_ms: u64) -> bool {
    let expected = if paused {
        previous_ms
    } else {
        previous_ms + elapsed_ms
    };
    expected.abs_diff(now_ms) > SEEK_TOLERANCE_MS
}

fn playback_status(state: &PlaybackState) -> PlaybackStatus {
    match (state.current(), state.paused) {
        (None, _) => PlaybackStatus::Stopped,
        (Some(_), true) => PlaybackStatus::Paused,
        (Some(_), false) => PlaybackStatus::Playing,
    }
}

fn volume(state: &PlaybackState) -> Volume {
    f64::from(state.volume) / 100.0
}

fn loop_status(repeat: RepeatMode) -> LoopStatus {
    match repeat {
        RepeatMode::Off => LoopStatus::None,
        RepeatMode::All => LoopStatus::Playlist,
        RepeatMode::One => LoopStatus::Track,
    }
}

fn repeat_mode(status: LoopStatus) -> RepeatMode {
    match status {
        LoopStatus::None => RepeatMode::Off,
        LoopStatus::Playlist => RepeatMode::All,
        LoopStatus::Track => RepeatMode::One,
    }
}

/// How many times `cycle_repeat` must run to get from `from` to `to`.
fn repeat_steps(from: RepeatMode, to: RepeatMode) -> usize {
    let mut mode = from;
    let mut steps = 0;
    while mode != to {
        mode = mode.next();
        steps += 1;
    }
    steps
}

fn micros(ms: u64) -> Time {
    Time::from_micros(i64::try_from(ms.saturating_mul(1000)).unwrap_or(i64::MAX))
}

#[derive(Debug, PartialEq, Eq)]
enum SeekAction {
    Next,
    To(u64),
}

/// What `Seek(offset)` does: a target at or past the end skips to the next song, one before the
/// start goes to the start.
fn seek_action(position_ms: u64, duration_ms: Option<u64>, offset_us: i64) -> SeekAction {
    let target = (position_ms as i64).saturating_add(offset_us / 1000);
    match duration_ms {
        Some(duration) if target >= duration as i64 => SeekAction::Next,
        _ => SeekAction::To(target.max(0) as u64),
    }
}

/// `/dev/lira/track/<uid>`, with anything a D-Bus object path can't hold replaced by `_`.
fn track_object_path(uid: i64) -> String {
    let id: String = uid
        .to_string()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("/dev/lira/track/{id}")
}

fn metadata(state: &PlaybackState, art: &Art) -> Metadata {
    let Some(entry) = state.current() else {
        return Metadata::new();
    };
    let track = &entry.item.track;
    let mut metadata = Metadata::new();
    if let Ok(id) = TrackId::try_from(track_object_path(entry.uid)) {
        metadata.set_trackid(Some(id));
    }
    metadata.set_title(Some(track.name.clone()));
    if !track.artist_names.is_empty() {
        metadata.set_artist(Some([track.artist_names.clone()]));
    }
    metadata.set_album(track.album_name.clone());
    let duration_ms = state
        .duration_ms
        .or(track.duration_ms.and_then(|ms| u64::try_from(ms).ok()));
    metadata.set_length(duration_ms.map(micros));
    metadata.set_art_url(art(track).as_deref().and_then(url_from_path));
    metadata
}

/// `file://` URL of an absolute path, percent-encoded.
fn url_from_path(path: &std::path::Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    if !path.is_absolute() {
        return None;
    }
    let mut url = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                url.push(byte as char)
            }
            _ => url.push_str(&format!("%{byte:02X}")),
        }
    }
    Some(url)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use lira_core::model::SourcedTrack;
    use lira_core::queue::PlayQueue;

    use super::*;

    fn track(name: &str) -> Track {
        Track {
            id: format!("id-{name}"),
            name: name.into(),
            album_id: Some("al".into()),
            album_name: Some("An Album".into()),
            artist_names: "An Artist".into(),
            disc_number: None,
            track_number: None,
            duration_ms: Some(200_000),
            image_item_id: Some("al".into()),
            image_tag: Some("tag".into()),
            is_favorite: false,
            date_created: None,
        }
    }

    fn state_with(tracks: Vec<Track>) -> PlaybackState {
        PlaybackState {
            queue: Arc::new(PlayQueue::default().add(SourcedTrack::all(1, tracks))),
            position_ms: 5_000,
            duration_ms: Some(180_000),
            paused: false,
            volume: 100,
            error: None,
        }
    }

    #[test]
    fn metadata_maps_the_current_song() {
        let state = state_with(vec![track("Song")]);
        let uid = state.current().unwrap().uid;
        let art = |_: &Track| Some(PathBuf::from("/home/a b/cover.jpg"));
        let m = metadata(&state, &art);
        assert_eq!(
            m.trackid().unwrap().as_str(),
            format!("/dev/lira/track/{uid}")
        );
        assert_eq!(m.title(), Some("Song"));
        assert_eq!(m.artist(), Some(vec!["An Artist".to_string()]));
        assert_eq!(m.album(), Some("An Album"));
        assert_eq!(m.length(), Some(Time::from_micros(180_000_000)));
        assert_eq!(m.art_url().as_deref(), Some("file:///home/a%20b/cover.jpg"));
    }

    #[test]
    fn length_falls_back_to_the_track_duration() {
        let mut state = state_with(vec![track("Song")]);
        state.duration_ms = None;
        let m = metadata(&state, &|_: &Track| None);
        assert_eq!(m.length(), Some(Time::from_micros(200_000_000)));
        assert_eq!(m.art_url(), None);
    }

    #[test]
    fn nothing_playing_is_stopped_with_empty_metadata() {
        let state = PlaybackState::default();
        assert_eq!(playback_status(&state), PlaybackStatus::Stopped);
        assert_eq!(metadata(&state, &|_: &Track| None), Metadata::new());
    }

    #[test]
    fn playback_status_follows_pause() {
        let mut state = state_with(vec![track("Song")]);
        assert_eq!(playback_status(&state), PlaybackStatus::Playing);
        state.paused = true;
        assert_eq!(playback_status(&state), PlaybackStatus::Paused);
    }

    #[test]
    fn loop_status_and_repeat_round_trip() {
        for mode in [RepeatMode::Off, RepeatMode::All, RepeatMode::One] {
            assert_eq!(repeat_mode(loop_status(mode)), mode);
        }
        assert_eq!(loop_status(RepeatMode::All), LoopStatus::Playlist);
        assert_eq!(loop_status(RepeatMode::One), LoopStatus::Track);
    }

    #[test]
    fn repeat_steps_cycle_forward() {
        use RepeatMode::*;
        assert_eq!(repeat_steps(Off, Off), 0);
        assert_eq!(repeat_steps(Off, All), 1);
        assert_eq!(repeat_steps(Off, One), 2);
        assert_eq!(repeat_steps(One, Off), 1);
        assert_eq!(repeat_steps(One, All), 2);
    }

    #[test]
    fn object_paths_are_valid() {
        for uid in [0, 7, -3, i64::MAX, i64::MIN] {
            let path = track_object_path(uid);
            assert!(zbus::ObjectPath::try_from(path.as_str()).is_ok());
        }
        assert_eq!(track_object_path(12), "/dev/lira/track/12");
        assert_eq!(track_object_path(-3), "/dev/lira/track/_3");
    }

    #[test]
    fn microseconds_conversion() {
        assert_eq!(micros(1_500).as_micros(), 1_500_000);
        assert_eq!(micros(u64::MAX).as_micros(), i64::MAX);
    }

    #[test]
    fn seeking_past_the_end_skips_to_the_next_song() {
        use SeekAction::*;
        assert_eq!(seek_action(10_000, Some(60_000), 5_000_000), To(15_000));
        assert_eq!(seek_action(10_000, Some(60_000), -20_000_000), To(0));
        assert_eq!(seek_action(50_000, Some(60_000), 30_000_000), Next);
        assert_eq!(seek_action(50_000, Some(60_000), 10_000_000), Next);
        assert_eq!(seek_action(50_000, None, 30_000_000), To(80_000));
    }

    #[test]
    fn seek_detection() {
        assert!(!is_seek(10_000, 1_000, false, 11_000));
        assert!(!is_seek(10_000, 1_000, false, 11_900));
        assert!(is_seek(10_000, 1_000, false, 40_000));
        assert!(is_seek(10_000, 1_000, false, 0));
        assert!(!is_seek(10_000, 30_000, true, 10_000));
        assert!(is_seek(10_000, 30_000, true, 40_000));
    }

    #[test]
    fn position_clock_ignores_song_changes() {
        let mut state = state_with(vec![track("A"), track("B")]);
        let mut clock = PositionClock::new(&state);
        state.position_ms = 90_000;
        assert_eq!(clock.update(&state), Some(90_000));
        state.queue = Arc::new(state.queue.move_to(state.queue.added[0].uid));
        state.position_ms = 0;
        assert_eq!(clock.update(&state), None);
    }

    #[test]
    fn view_changes_name_only_what_changed() {
        let art = |_: &Track| None;
        let mut state = state_with(vec![track("Song")]);
        let before = View::of(&state, &art);
        assert!(View::of(&state, &art).changes_from(&before).is_empty());
        state.paused = true;
        let after = View::of(&state, &art);
        assert_eq!(
            after.changes_from(&before),
            vec![Property::PlaybackStatus(PlaybackStatus::Paused)]
        );
    }

    #[test]
    fn volume_follows_the_playback_state() {
        let art = |_: &Track| None;
        let mut state = state_with(vec![track("Song")]);
        let before = View::of(&state, &art);
        state.volume = 40;
        let after = View::of(&state, &art);
        assert_eq!(after.changes_from(&before), vec![Property::Volume(0.4)]);
    }

    #[test]
    fn file_urls_are_absolute_and_encoded() {
        assert_eq!(url_from_path(Path::new("rel/x.jpg")), None);
        assert_eq!(
            url_from_path(Path::new("/c/é#.jpg")).as_deref(),
            Some("file:///c/%C3%A9%23.jpg")
        );
    }
}
