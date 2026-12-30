use std::sync::Arc;

use rand::rngs::StdRng;
use tokio::sync::{mpsc, oneshot, watch};

use crate::clock::Clock;
use crate::model::{SourcedTrack, TrackRef};
use crate::playability::{Playability, playable_slice};
use crate::queue::{PlayQueue, QueueEntry, RepeatMode};
use crate::report::PlayReporter;
use crate::server::{AudioBackend, BackendEvent, EntryToken, Location, Locator, ReplayGain};
use crate::store::Store;

/// What the coordinator needs besides the backend.
pub struct CoordinatorDeps {
    pub locator: Arc<dyn Locator>,
    pub store: Store,
    pub reporter: PlayReporter,
    pub clock: Arc<dyn Clock>,
    /// Which songs can play now. Songs that can't are left out of plays and skipped in the queue; a song that fails
    /// to load while offline skips to the next one that can play. A playing song whose account signs out stops.
    pub playability: watch::Receiver<Playability>,
}

#[derive(Debug, Clone)]
pub struct PlaybackState {
    pub queue: Arc<PlayQueue<SourcedTrack>>,
    pub position_ms: u64,
    pub duration_ms: Option<u64>,
    pub paused: bool,
    /// Percent, 0 to 100.
    pub volume: u8,
    /// Why playback stopped, in words for the user.
    pub error: Option<String>,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            queue: Arc::default(),
            position_ms: 0,
            duration_ms: None,
            paused: true,
            volume: 100,
            error: None,
        }
    }
}

impl PlaybackState {
    /// The song playing now.
    pub fn current(&self) -> Option<&QueueEntry<SourcedTrack>> {
        self.queue.current()
    }
}

enum Command {
    Play {
        tracks: Vec<SourcedTrack>,
        start_index: Option<usize>,
        source_name: String,
        shuffle: bool,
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
    SetReplayGain(ReplayGain),
    Settled(oneshot::Sender<()>),
    Shutdown(oneshot::Sender<()>),
}

/// Drives playback; cheap to clone. Commands are handled in the order they are sent.
#[derive(Clone)]
pub struct PlaybackHandle {
    commands: mpsc::UnboundedSender<Command>,
    state: watch::Receiver<PlaybackState>,
}

impl PlaybackHandle {
    pub fn state(&self) -> watch::Receiver<PlaybackState> {
        self.state.clone()
    }

    /// Makes `tracks` the queue's source, called `source_name` in "Next from", and starts playing `start_index`,
    /// or the first song when it is `None`. Songs that can't play right now are left out; nothing plays when
    /// `start_index`'s can't.
    pub fn play(
        &self,
        tracks: Vec<SourcedTrack>,
        start_index: Option<usize>,
        source_name: impl Into<String>,
    ) {
        self.send(Command::Play {
            tracks,
            start_index,
            source_name: source_name.into(),
            shuffle: false,
        });
    }

    /// Turns shuffle on and plays `tracks` from a random song, as `play` does.
    pub fn shuffle(&self, tracks: Vec<SourcedTrack>, source_name: impl Into<String>) {
        self.send(Command::Play {
            tracks,
            start_index: None,
            source_name: source_name.into(),
            shuffle: true,
        });
    }

    /// Adds the songs of `tracks` that can play right now to "Next in queue".
    pub fn add_to_queue(&self, tracks: Vec<SourcedTrack>) {
        self.send(Command::AddToQueue(tracks));
    }

    /// Plays the queue entry `uid`.
    pub fn skip_to(&self, uid: i64) {
        self.send(Command::SkipTo(uid));
    }

    pub fn toggle_play_pause(&self) {
        self.send(Command::TogglePlayPause);
    }

    pub fn next(&self) {
        self.send(Command::Next);
    }

    /// Restarts the song when it is past its first 3 seconds, otherwise goes to the previous one.
    pub fn previous(&self) {
        self.send(Command::Previous);
    }

    pub fn seek(&self, position_ms: u64) {
        self.send(Command::Seek(position_ms));
    }

    pub fn toggle_shuffle(&self) {
        self.send(Command::ToggleShuffle);
    }

    /// Off, then all, then one.
    pub fn cycle_repeat(&self) {
        self.send(Command::CycleRepeat);
    }

    /// Removes an added or upcoming song.
    pub fn remove(&self, uid: i64) {
        self.send(Command::Remove(uid));
    }

    /// Moves an added song between two indexes of the added songs.
    pub fn move_added(&self, from: usize, to: usize) {
        self.send(Command::MoveAdded { from, to });
    }

    /// Moves an upcoming song between two indexes of the upcoming songs.
    pub fn move_upcoming(&self, from: usize, to: usize) {
        self.send(Command::MoveUpcoming { from, to });
    }

    pub fn set_volume(&self, percent: u8) {
        self.send(Command::SetVolume(percent));
    }

    pub fn set_replay_gain(&self, mode: ReplayGain) {
        self.send(Command::SetReplayGain(mode));
    }

    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    /// Saves the position, stops and releases the backend and waits until every play report has been sent or
    /// kept for later. Commands sent afterwards do nothing.
    pub async fn shutdown(&self) {
        let (done, wait) = oneshot::channel();
        if self.commands.send(Command::Shutdown(done)).is_ok() {
            let _ = wait.await;
        }
    }

    /// Resolves once every command sent before it, and every backend event sent before it, has been handled.
    pub async fn settled(&self) {
        let (done, wait) = oneshot::channel();
        if self.commands.send(Command::Settled(done)).is_ok() {
            let _ = wait.await;
        }
    }
}

/// Owns the play queue and keeps the backend's current and preloaded entries in step with it.
pub struct PlaybackCoordinator {
    backend: Box<dyn AudioBackend>,
    locator: Arc<dyn Locator>,
    store: Store,
    reporter: PlayReporter,
    clock: Arc<dyn Clock>,
    playability_rx: watch::Receiver<Playability>,
    playability: Playability,
    /// The current song failed to load and nothing has loaded since.
    failed: bool,
    rng: StdRng,
    queue: Arc<PlayQueue<SourcedTrack>>,
    /// The entry the backend plays; `None` while it is idle.
    loaded: Option<Slot>,
    /// Entries handed to the backend as its next one since the last load, oldest first. The backend may still
    /// advance to one that was since replaced.
    preloads: Vec<Slot>,
    /// The queue entry the backend was last told to preload.
    preloaded_uid: Option<i64>,
    last_token: EntryToken,
    position_ms: u64,
    duration_ms: Option<u64>,
    paused: bool,
    volume: u8,
    error: Option<String>,
    last_position_save_ms: i64,
    state: watch::Sender<PlaybackState>,
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    token: EntryToken,
    uid: i64,
}

const RESTART_AFTER_MS: u64 = 3_000;
const POSITION_SAVE_INTERVAL_MS: i64 = 5_000;

impl PlaybackCoordinator {
    /// Runs the coordinator on a task of its own until every handle is dropped. Must be called within a tokio
    /// runtime.
    pub fn spawn(
        backend: impl AudioBackend,
        events: mpsc::UnboundedReceiver<BackendEvent>,
        deps: CoordinatorDeps,
    ) -> PlaybackHandle {
        let (commands, commands_rx) = mpsc::unbounded_channel();
        let (state, state_rx) = watch::channel(PlaybackState::default());
        let mut playability_rx = deps.playability;
        let playability = playability_rx.borrow_and_update().clone();
        let coordinator = Self {
            backend: Box::new(backend),
            locator: deps.locator,
            store: deps.store,
            reporter: deps.reporter,
            clock: deps.clock,
            playability_rx,
            playability,
            failed: false,
            rng: rand::make_rng(),
            queue: Arc::default(),
            loaded: None,
            preloads: Vec::new(),
            preloaded_uid: None,
            last_token: 0,
            position_ms: 0,
            duration_ms: None,
            paused: true,
            volume: PlaybackState::default().volume,
            error: None,
            last_position_save_ms: 0,
            state,
        };
        tokio::spawn(coordinator.run(events, commands_rx));
        PlaybackHandle {
            commands,
            state: state_rx,
        }
    }

    async fn run(
        mut self,
        mut events: mpsc::UnboundedReceiver<BackendEvent>,
        mut commands: mpsc::UnboundedReceiver<Command>,
    ) {
        self.restore().await;
        self.publish();
        let mut playability_open = true;
        let mut events_open = true;
        let mut finished = None;
        loop {
            // Biased: an event or playability change sent before a command is handled before it.
            tokio::select! {
                biased;
                changed = self.playability_rx.changed(), if playability_open => match changed {
                    Ok(()) => self.playability_changed().await,
                    Err(_) => playability_open = false,
                },
                event = events.recv(), if events_open => match event {
                    Some(event) => self.on_event(event).await,
                    None => events_open = false,
                },
                command = commands.recv() => match command {
                    Some(Command::Shutdown(done)) => {
                        finished = Some(done);
                        break;
                    }
                    Some(command) => self.on_command(command).await,
                    None => break,
                },
            }
            self.publish();
        }
        if self.loaded.is_some() {
            self.save_position().await;
        }
        self.unload();
        self.paused = true;
        self.publish();
        drop(commands);
        let PlaybackCoordinator {
            backend, reporter, ..
        } = self;
        reporter.close().await;
        // Releasing the backend can block (mpv joins its thread), so it happens off the runtime's workers.
        let _ = tokio::task::spawn_blocking(move || drop(backend)).await;
        if let Some(done) = finished {
            let _ = done.send(());
        }
    }

    async fn on_command(&mut self, command: Command) {
        match command {
            Command::Play {
                tracks,
                start_index,
                source_name,
                shuffle,
            } => {
                let Some((tracks, start)) =
                    playable_slice(tracks, start_index, |t| self.locatable(t))
                else {
                    return;
                };
                let (base, start) = if shuffle {
                    (Arc::new(self.queue.set_shuffle(true, &mut self.rng)), None)
                } else {
                    (self.queue.clone(), start)
                };
                self.queue = Arc::new(base.start(tracks, start, Some(source_name), &mut self.rng));
                self.load_current(0, false);
                self.save_queue().await;
            }
            Command::AddToQueue(tracks) => {
                let tracks: Vec<SourcedTrack> =
                    tracks.into_iter().filter(|t| self.locatable(t)).collect();
                if tracks.is_empty() {
                    return;
                }
                let had_current = self.queue.current().is_some();
                self.queue = Arc::new(self.queue.add(tracks));
                if had_current {
                    self.sync_next(false);
                } else {
                    self.load_current(0, true);
                }
                self.save_queue().await;
            }
            Command::SkipTo(uid) => {
                if self.current_uid() == Some(uid) {
                    self.resume();
                    return;
                }
                let queue = self.queue.move_to(uid);
                if queue.current().map(|e| e.uid) != Some(uid) {
                    return;
                }
                self.queue = Arc::new(queue);
                self.load_current(0, false);
                self.save_queue().await;
            }
            Command::TogglePlayPause => {
                if self.paused {
                    self.resume();
                } else if self.loaded.is_some() {
                    self.set_paused(true);
                    self.save_position().await;
                }
            }
            Command::Next => {
                let Some(uid) = self.following().map(|e| e.uid) else {
                    return;
                };
                self.go_to(uid).await;
            }
            Command::Previous => {
                if self.position_ms > RESTART_AFTER_MS {
                    self.seek(0).await;
                } else if let Some(uid) = self.previous_uid() {
                    self.go_to(uid).await;
                } else {
                    self.seek(0).await;
                }
            }
            Command::Seek(position_ms) => self.seek(position_ms).await,
            Command::ToggleShuffle => {
                let on = !self.queue.shuffle;
                self.change_queue(|q, rng| q.set_shuffle(on, rng)).await;
            }
            Command::CycleRepeat => {
                let mode = self.queue.repeat.next();
                self.change_queue(|q, _| q.set_repeat(mode)).await;
            }
            Command::Remove(uid) => self.change_queue(|q, _| q.remove(uid)).await,
            Command::MoveAdded { from, to } => {
                self.change_queue(|q, _| q.move_added(from, to)).await
            }
            Command::MoveUpcoming { from, to } => {
                self.change_queue(|q, _| q.move_upcoming(from, to)).await
            }
            Command::SetVolume(percent) => {
                self.volume = percent.min(100);
                self.backend.set_volume(self.volume);
            }
            Command::SetReplayGain(mode) => self.backend.set_replay_gain(mode),
            Command::Settled(done) | Command::Shutdown(done) => {
                let _ = done.send(());
            }
        }
    }

    async fn on_event(&mut self, event: BackendEvent) {
        match event {
            BackendEvent::Position {
                token,
                position_ms,
                duration_ms,
            } => {
                if !self.is_loaded(token) {
                    return;
                }
                self.position_ms = position_ms;
                if duration_ms.is_some() {
                    self.duration_ms = duration_ms;
                }
                self.report();
                if self.clock.now_ms() - self.last_position_save_ms >= POSITION_SAVE_INTERVAL_MS {
                    self.save_position().await;
                }
            }
            BackendEvent::Paused(paused) => {
                if self.loaded.is_none() || paused == self.paused {
                    return;
                }
                self.paused = paused;
                self.report();
                if paused {
                    self.save_position().await;
                }
            }
            BackendEvent::AdvancedToNext { token } => self.advanced(token).await,
            BackendEvent::Ended { token, position_ms } => {
                if !self.is_loaded(token) {
                    return;
                }
                self.reporter.ended(position_ms as i64);
                self.forget_backend();
                let next = self.following().map(|e| e.uid);
                match next {
                    Some(uid) => {
                        self.queue = Arc::new(self.queue.move_to(uid));
                        self.load_current(0, false);
                        self.save_queue().await;
                    }
                    None => {
                        self.paused = true;
                        self.position_ms = 0;
                        self.save_position().await;
                    }
                }
            }
            BackendEvent::Failed { token, reason } => {
                if self.preloads.iter().any(|s| s.token == token) {
                    self.advanced(token).await;
                }
                if !self.is_loaded(token) {
                    return;
                }
                tracing::warn!(%reason, "playback failed");
                self.unload();
                self.paused = true;
                self.error = Some(reason);
                self.failed = true;
                if self.playability.is_offline() {
                    self.skip_failed().await;
                }
            }
        }
    }

    async fn playability_changed(&mut self) {
        self.playability = self.playability_rx.borrow_and_update().clone();
        let signed_out = self
            .loaded
            .and_then(|_| self.queue.current())
            .is_some_and(|e| !self.playability.is_available(e.item.account));
        if signed_out {
            self.unload();
            self.paused = true;
            self.save_position().await;
        }
        if self.failed && self.playability.is_offline() {
            self.skip_failed().await;
        }
        self.sync_next(false);
    }

    /// The current song failed to load while offline: plays the next song that can, as if the ones between weren't
    /// queued.
    async fn skip_failed(&mut self) {
        self.failed = false;
        let current = self.current_uid();
        let Some(uid) = self
            .following()
            .map(|e| e.uid)
            .filter(|uid| Some(*uid) != current)
        else {
            return;
        };
        self.queue = Arc::new(self.queue.move_to(uid));
        self.load_current(0, false);
        self.save_queue().await;
    }

    /// The backend moved on to the preloaded entry `token`, which may have been replaced since.
    async fn advanced(&mut self, token: EntryToken) {
        let Some(index) = self.preloads.iter().position(|s| s.token == token) else {
            return;
        };
        let slot = self.preloads[index];
        self.preloads.drain(..=index);
        self.reporter
            .ended(self.duration_ms.unwrap_or(self.position_ms) as i64);
        let queue = self.queue.move_to(slot.uid);
        if queue.current().map(|e| e.uid) != Some(slot.uid) {
            // The entry left the queue after it was preloaded: play what the queue has next instead.
            match self.queue.next_where(|t| self.locatable(t)).map(|e| e.uid) {
                Some(uid) => {
                    self.queue = Arc::new(self.queue.move_to(uid));
                    self.load_current(0, self.paused);
                }
                None => self.unload(),
            }
            self.save_queue().await;
            return;
        }
        self.queue = Arc::new(queue);
        self.loaded = Some(slot);
        self.position_ms = 0;
        self.duration_ms = self.current_duration();
        self.error = None;
        // What the backend holds as next is unknown after a race, so it is always sent again.
        self.sync_next(true);
        self.save_queue().await;
    }

    /// Loads the saved queue, without the songs deleted since, paused where it was.
    async fn restore(&mut self) {
        let saved = match self.store.saved_queue().await {
            Ok(Some(saved)) => saved,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, "couldn't read the saved queue");
                return;
            }
        };
        let refs: Vec<TrackRef> = saved.queue.flat().iter().map(|e| e.item.clone()).collect();
        let tracks = match self.store.sourced_tracks(&refs).await {
            Ok(tracks) => tracks,
            Err(error) => {
                tracing::warn!(%error, "couldn't read the saved queue's songs");
                return;
            }
        };
        let queue = saved.queue.filter_map(|r| {
            let track = tracks.get(r)?.clone();
            Some(SourcedTrack::new(r.account, track))
        });
        let same_song = queue.current().map(|e| e.item.track_ref())
            == saved.queue.current().map(|e| e.item.clone());
        let position_ms = if same_song {
            saved.position_ms.max(0) as u64
        } else {
            0
        };
        self.queue = Arc::new(queue);
        // The session signs in after the coordinator starts: a Jellyfin song waits for a resume to load.
        match self.queue.current() {
            Some(e) if self.locatable(&e.item) => self.load_current(position_ms, true),
            Some(_) => {
                self.position_ms = position_ms;
                self.duration_ms = self.current_duration();
            }
            None => {}
        }
    }

    /// Loads the queue's current song, or the next playable one when it can't play.
    fn load_current(&mut self, start_ms: u64, paused: bool) {
        let mut start_ms = start_ms;
        let current = self.queue.current().map(|e| e.uid);
        let playable = self
            .queue
            .current()
            .is_some_and(|e| self.locatable(&e.item));
        if current.is_some() && !playable {
            match self.queue.next_where(|t| self.locatable(t)).map(|e| e.uid) {
                Some(uid) => {
                    self.queue = Arc::new(self.queue.move_to(uid));
                    start_ms = 0;
                }
                None => {
                    self.unload();
                    self.error = Some("This song can't be played right now.".into());
                    return;
                }
            }
        }
        let Some((uid, location)) = self
            .queue
            .current()
            .and_then(|e| Some((e.uid, self.locate(&e.item)?)))
        else {
            self.unload();
            return;
        };
        let token = self.fresh_token();
        let next = self.next_target().map(|(uid, location)| {
            let token = self.fresh_token();
            (Slot { token, uid }, location)
        });
        self.preloads = next.iter().map(|(slot, _)| *slot).collect();
        self.preloaded_uid = next.as_ref().map(|(slot, _)| slot.uid);
        self.loaded = Some(Slot { token, uid });
        self.backend.load(
            (token, location),
            next.map(|(slot, location)| (slot.token, location)),
            start_ms,
            paused,
        );
        self.position_ms = start_ms;
        self.duration_ms = self.current_duration();
        self.paused = paused;
        self.error = None;
        self.failed = false;
    }

    /// Tells the backend which entry follows the current one, unless it already has it and `force` is off.
    fn sync_next(&mut self, force: bool) {
        if self.loaded.is_none() {
            return;
        }
        let target = self.next_target();
        let uid = target.as_ref().map(|(uid, _)| *uid);
        if !force && uid == self.preloaded_uid {
            return;
        }
        let next = target.map(|(uid, location)| {
            let token = self.fresh_token();
            self.preloads.push(Slot { token, uid });
            (token, location)
        });
        self.preloaded_uid = uid;
        self.backend.set_next(next);
    }

    /// The entry the backend should play after the current one: the current one again when repeating it.
    fn next_target(&self) -> Option<(i64, Location)> {
        let current = self.queue.current()?;
        let entry = if self.queue.repeat == RepeatMode::One {
            current
        } else {
            self.following()?
        };
        Some((entry.uid, self.locate(&entry.item)?))
    }

    /// The first playable entry after the current one. Repeating all, that is the current one again when nothing
    /// else can play.
    fn following(&self) -> Option<&QueueEntry<SourcedTrack>> {
        self.queue.next_where(|t| self.locatable(t)).or_else(|| {
            self.queue
                .current()
                .filter(|e| self.queue.repeat == RepeatMode::All && self.locatable(&e.item))
        })
    }

    fn previous_uid(&self) -> Option<i64> {
        let index = self.queue.current_index()?;
        let flat = self.queue.flat();
        let before = flat[..index].iter().rev();
        let wrapped = if self.queue.repeat == RepeatMode::All {
            &flat[index + 1..]
        } else {
            &[]
        };
        before
            .chain(wrapped.iter().rev())
            .find(|e| self.locatable(&e.item))
            .map(|e| e.uid)
    }

    async fn go_to(&mut self, uid: i64) {
        self.queue = Arc::new(self.queue.move_to(uid));
        self.load_current(0, self.paused);
        self.save_queue().await;
    }

    async fn change_queue(
        &mut self,
        change: impl FnOnce(&PlayQueue<SourcedTrack>, &mut StdRng) -> PlayQueue<SourcedTrack>,
    ) {
        self.queue = Arc::new(change(&self.queue, &mut self.rng));
        self.sync_next(false);
        self.save_queue().await;
    }

    async fn seek(&mut self, position_ms: u64) {
        if self.loaded.is_some() {
            self.backend.seek(position_ms);
        }
        self.position_ms = position_ms;
        self.save_position().await;
    }

    fn resume(&mut self) {
        if self.loaded.is_some() {
            self.set_paused(false);
        } else if self.queue.current().is_some() {
            self.load_current(self.position_ms, false);
        }
    }

    fn set_paused(&mut self, paused: bool) {
        self.backend.set_paused(paused);
        self.paused = paused;
        self.report();
    }

    /// Stops the backend and ends the play report.
    fn unload(&mut self) {
        if self.loaded.is_some() {
            self.backend.stop();
        }
        self.forget_backend();
        self.reporter.update(
            None,
            self.position_ms as i64,
            self.duration_ms.map(|d| d as i64),
            true,
        );
    }

    fn forget_backend(&mut self) {
        self.loaded = None;
        self.preloads.clear();
        self.preloaded_uid = None;
    }

    fn report(&mut self) {
        let track = self
            .loaded
            .and_then(|_| self.queue.current())
            .map(|e| (e.item.account, e.item.track.id.clone()));
        self.reporter.update(
            track.as_ref().map(|(account, id)| (*account, id.as_str())),
            self.position_ms as i64,
            self.duration_ms.map(|d| d as i64),
            self.paused,
        );
    }

    async fn save_queue(&mut self) {
        self.last_position_save_ms = self.clock.now_ms();
        let refs = self.queue.filter_map(|t| Some(t.track_ref()));
        if let Err(error) = self.store.save_queue(&refs, self.position_ms as i64).await {
            tracing::warn!(%error, "couldn't save the queue");
        }
    }

    async fn save_position(&mut self) {
        self.last_position_save_ms = self.clock.now_ms();
        if let Err(error) = self
            .store
            .save_queue_position(self.position_ms as i64)
            .await
        {
            tracing::warn!(%error, "couldn't save the position");
        }
    }

    fn publish(&self) {
        let next = PlaybackState {
            queue: self.queue.clone(),
            position_ms: self.position_ms,
            duration_ms: self.duration_ms,
            paused: self.paused,
            volume: self.volume,
            error: self.error.clone(),
        };
        self.state.send_if_modified(|state| {
            let changed = !Arc::ptr_eq(&state.queue, &next.queue)
                || state.position_ms != next.position_ms
                || state.duration_ms != next.duration_ms
                || state.paused != next.paused
                || state.volume != next.volume
                || state.error != next.error;
            if changed {
                *state = next;
            }
            changed
        });
    }

    fn is_loaded(&self, token: EntryToken) -> bool {
        self.loaded.is_some_and(|s| s.token == token)
    }

    fn current_uid(&self) -> Option<i64> {
        self.queue.current().map(|e| e.uid)
    }

    fn current_duration(&self) -> Option<u64> {
        self.queue
            .current()
            .and_then(|e| e.item.track.duration_ms)
            .map(|d| d.max(0) as u64)
    }

    fn locatable(&self, song: &SourcedTrack) -> bool {
        self.playability.is_playable(song.account, &song.track.id) && self.locate(song).is_some()
    }

    fn locate(&self, song: &SourcedTrack) -> Option<Location> {
        self.locator.locate(song.account, &song.track)
    }

    fn fresh_token(&mut self) -> EntryToken {
        self.last_token += 1;
        self.last_token
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::FakeClock;
    use crate::history::PlayHistory;
    use crate::history::tests::{FakePlayHistoryServer, add_account, pending_ids};
    use crate::model::{Account, AccountId, PlayReport, Track, TrackRef};
    use crate::report::tests::FakePlayReportServer;
    use std::collections::HashSet;
    use std::sync::Mutex;

    /// A backend call, with each location reduced to the id of the song it plays.
    #[derive(Debug, Clone, PartialEq)]
    enum Call {
        Load {
            current: (EntryToken, String),
            next: Option<(EntryToken, String)>,
            start_ms: u64,
            paused: bool,
        },
        SetNext(Option<(EntryToken, String)>),
        SetPaused(bool),
        Seek(u64),
        Stop,
        SetVolume(u8),
        SetReplayGain(ReplayGain),
        Released,
    }

    struct RecordingBackend(Arc<Mutex<Vec<Call>>>);

    impl Drop for RecordingBackend {
        fn drop(&mut self) {
            self.0.lock().unwrap().push(Call::Released);
        }
    }

    fn song(entry: (EntryToken, Location)) -> (EntryToken, String) {
        match entry.1 {
            Location::Stream { url, .. } => (entry.0, url),
            Location::File(path) => (entry.0, path.display().to_string()),
        }
    }

    impl AudioBackend for RecordingBackend {
        fn load(
            &mut self,
            current: (EntryToken, Location),
            next: Option<(EntryToken, Location)>,
            start_ms: u64,
            paused: bool,
        ) {
            self.0.lock().unwrap().push(Call::Load {
                current: song(current),
                next: next.map(song),
                start_ms,
                paused,
            });
        }
        fn set_next(&mut self, next: Option<(EntryToken, Location)>) {
            self.0.lock().unwrap().push(Call::SetNext(next.map(song)));
        }
        fn set_paused(&mut self, paused: bool) {
            self.0.lock().unwrap().push(Call::SetPaused(paused));
        }
        fn seek(&mut self, position_ms: u64) {
            self.0.lock().unwrap().push(Call::Seek(position_ms));
        }
        fn stop(&mut self) {
            self.0.lock().unwrap().push(Call::Stop);
        }
        fn set_volume(&mut self, percent: u8) {
            self.0.lock().unwrap().push(Call::SetVolume(percent));
        }
        fn set_replay_gain(&mut self, mode: ReplayGain) {
            self.0.lock().unwrap().push(Call::SetReplayGain(mode));
        }
    }

    /// Streams every song at a URL that is its id, except the unplayable ones.
    struct FakeLocator {
        unplayable: HashSet<String>,
    }

    impl Locator for FakeLocator {
        fn locate(&self, _account: AccountId, track: &Track) -> Option<Location> {
            (!self.unplayable.contains(&track.id)).then(|| Location::Stream {
                url: track.id.clone(),
                headers: Vec::new(),
            })
        }
    }

    fn track(id: &str) -> Track {
        Track {
            id: id.into(),
            name: id.to_uppercase(),
            album_id: Some("album".into()),
            album_name: Some("Album".into()),
            artist_names: "Artist".into(),
            disc_number: None,
            track_number: None,
            duration_ms: Some(200_000),
            image_item_id: None,
            image_tag: None,
            is_favorite: false,
            date_created: None,
        }
    }

    const ALBUM: [&str; 4] = ["s0", "s1", "s2", "s3"];

    struct Harness {
        handle: PlaybackHandle,
        calls: Arc<Mutex<Vec<Call>>>,
        events: mpsc::UnboundedSender<BackendEvent>,
        reports: Arc<FakePlayReportServer>,
        clock: Arc<FakeClock>,
        account: watch::Sender<Option<Account>>,
        online: watch::Sender<bool>,
        playability: watch::Sender<Playability>,
        store: Store,
        /// The account signed in at the start.
        jellyfin: AccountId,
        local: AccountId,
    }

    /// A store with songs s0 to s3 and x on a Jellyfin account and l0 to l2 on the local one.
    async fn new_store() -> (Store, Account) {
        let store = Store::open_in_memory().unwrap();
        let id = add_account(&store, "user").await;
        let mut tracks: Vec<Track> = ALBUM.map(track).to_vec();
        tracks.push(track("x"));
        store.upsert_tracks(id, tracks).await.unwrap();
        let local = store.local_account().await.unwrap();
        store
            .upsert_tracks(local, ["l0", "l1", "l2"].map(track).to_vec())
            .await
            .unwrap();
        let account = store.account(id).await.unwrap().unwrap();
        (store, account)
    }

    impl Harness {
        async fn new() -> Self {
            let (store, account) = new_store().await;
            Self::with(store, account, &[]).await
        }

        async fn with(store: Store, account: Account, unplayable: &[&str]) -> Self {
            Self::build(store, account, unplayable, true).await
        }

        /// A coordinator that starts with `account` signed in, or with nobody signed in yet.
        async fn build(
            store: Store,
            account: Account,
            unplayable: &[&str],
            signed_in: bool,
        ) -> Self {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let (events, events_rx) = mpsc::unbounded_channel();
            let reports = Arc::new(FakePlayReportServer::default());
            let clock = Arc::new(FakeClock::new(0));
            let jellyfin = account.id;
            let local = store.local_account().await.unwrap();
            let account_tx = watch::channel(Some(account)).0;
            let online = watch::channel(true).0;
            let playability = watch::channel(Playability::new(
                true,
                signed_in.then_some(jellyfin),
                local,
                [],
            ))
            .0;
            let account = account_tx.subscribe();
            let reporter = PlayReporter::spawn(
                reports.clone(),
                PlayHistory::new(store.clone(), Arc::new(FakePlayHistoryServer::default())),
                account.clone(),
                online.subscribe(),
                clock.clone(),
            );
            let deps = CoordinatorDeps {
                locator: Arc::new(FakeLocator {
                    unplayable: unplayable.iter().map(|s| s.to_string()).collect(),
                }),
                store: store.clone(),
                reporter,
                clock: clock.clone(),
                playability: playability.subscribe(),
            };
            let handle =
                PlaybackCoordinator::spawn(RecordingBackend(calls.clone()), events_rx, deps);
            handle.settled().await;
            Self {
                handle,
                calls,
                events,
                reports,
                clock,
                account: account_tx,
                online,
                playability,
                store,
                jellyfin,
                local,
            }
        }

        /// The Jellyfin song `id`.
        fn song(&self, id: &str) -> SourcedTrack {
            SourcedTrack::new(self.jellyfin, track(id))
        }

        fn local_song(&self, id: &str) -> SourcedTrack {
            SourcedTrack::new(self.local, track(id))
        }

        fn album(&self) -> Vec<SourcedTrack> {
            ALBUM.map(|id| self.song(id)).to_vec()
        }

        /// Signs out of Jellyfin, as the session and playability tell the coordinator.
        async fn sign_out(&self) {
            self.account.send_replace(None);
            self.playability
                .send_replace(Playability::new(true, None, self.local, []));
            self.handle.settled().await;
        }

        /// Turns offline with only `downloaded` playable.
        async fn go_offline(&self, downloaded: &[&str]) {
            let downloaded = downloaded.iter().map(|s| s.to_string());
            self.playability.send_replace(Playability::new(
                false,
                Some(self.jellyfin),
                self.local,
                downloaded,
            ));
            self.handle.settled().await;
        }

        fn take_calls(&self) -> Vec<Call> {
            std::mem::take(&mut *self.calls.lock().unwrap())
        }

        async fn send(&self, event: BackendEvent) {
            self.events.send(event).unwrap();
            self.handle.settled().await;
        }

        fn state(&self) -> PlaybackState {
            self.handle.state().borrow().clone()
        }

        fn current(&self) -> Option<String> {
            self.state().current().map(|e| e.item.track.id.clone())
        }

        /// Plays the album from `index` and returns the tokens of the loaded song and of the preloaded one.
        async fn play_album(&self, index: usize) -> (EntryToken, Option<EntryToken>) {
            self.handle.play(self.album(), Some(index), "Album");
            self.handle.settled().await;
            match self.take_calls().as_slice() {
                [Call::Load { current, next, .. }] => (current.0, next.as_ref().map(|n| n.0)),
                calls => panic!("expected one load, got {calls:?}"),
            }
        }
    }

    fn load(
        current: (EntryToken, &str),
        next: Option<(EntryToken, &str)>,
        start_ms: u64,
        paused: bool,
    ) -> Call {
        Call::Load {
            current: (current.0, current.1.into()),
            next: next.map(|(t, s)| (t, s.into())),
            start_ms,
            paused,
        }
    }

    /// The song ids of the calls, without their tokens.
    fn songs(calls: &[Call]) -> Vec<String> {
        calls
            .iter()
            .map(|call| match call {
                Call::Load { current, next, .. } => format!(
                    "load {} next {}",
                    current.1,
                    next.as_ref().map_or("-", |n| n.1.as_str())
                ),
                Call::SetNext(next) => {
                    format!("next {}", next.as_ref().map_or("-", |n| n.1.as_str()))
                }
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[tokio::test]
    async fn playing_an_album_loads_the_first_song_and_preloads_the_second() {
        let h = Harness::new().await;
        h.handle.play(h.album(), Some(0), "Album");
        h.handle.settled().await;

        let calls = h.take_calls();
        let [Call::Load { current, next, .. }] = calls.as_slice() else {
            panic!("expected one load, got {calls:?}");
        };
        let next_token = next.as_ref().unwrap().0;
        assert_ne!(current.0, next_token);
        assert_eq!(
            calls,
            [load((current.0, "s0"), Some((next_token, "s1")), 0, false)]
        );
        assert_eq!(h.current().as_deref(), Some("s0"));
        assert!(!h.state().paused);
        assert_eq!(h.state().queue.source_name.as_deref(), Some("Album"));
    }

    #[tokio::test]
    async fn advancing_to_the_preloaded_song_moves_the_queue_and_preloads_the_one_after() {
        let h = Harness::new().await;
        let (_, next) = h.play_album(0).await;

        h.send(BackendEvent::AdvancedToNext {
            token: next.unwrap(),
        })
        .await;

        assert_eq!(h.current().as_deref(), Some("s1"));
        assert_eq!(songs(&h.take_calls()), ["next s2"]);
    }

    #[tokio::test]
    async fn adding_to_the_queue_while_playing_preloads_the_added_song() {
        let h = Harness::new().await;
        h.play_album(0).await;

        h.handle.add_to_queue(vec![h.song("x")]);
        h.handle.settled().await;

        assert_eq!(songs(&h.take_calls()), ["next x"]);
    }

    #[tokio::test]
    async fn repeat_one_preloads_the_current_song() {
        let h = Harness::new().await;
        h.play_album(0).await;

        h.handle.cycle_repeat();
        h.handle.cycle_repeat();
        h.handle.settled().await;

        assert_eq!(h.state().queue.repeat, RepeatMode::One);
        assert_eq!(songs(&h.take_calls()), ["next s0"]);
    }

    #[tokio::test]
    async fn repeat_all_wraps_to_the_first_song() {
        let h = Harness::new().await;
        h.play_album(3).await;

        h.handle.cycle_repeat();
        h.handle.settled().await;

        assert_eq!(songs(&h.take_calls()), ["next s0"]);
    }

    #[tokio::test]
    async fn previous_past_three_seconds_restarts_the_song() {
        let h = Harness::new().await;
        let (token, _) = h.play_album(1).await;
        h.send(BackendEvent::Position {
            token,
            position_ms: 5_000,
            duration_ms: Some(200_000),
        })
        .await;

        h.handle.previous();
        h.handle.settled().await;

        assert_eq!(h.take_calls(), [Call::Seek(0)]);
        assert_eq!(h.current().as_deref(), Some("s1"));
    }

    #[tokio::test]
    async fn previous_in_the_first_seconds_loads_the_previous_song() {
        let h = Harness::new().await;
        let (token, _) = h.play_album(1).await;
        h.send(BackendEvent::Position {
            token,
            position_ms: 1_000,
            duration_ms: Some(200_000),
        })
        .await;

        h.handle.previous();
        h.handle.settled().await;

        assert_eq!(songs(&h.take_calls()), ["load s0 next s1"]);
        assert_eq!(h.current().as_deref(), Some("s0"));
    }

    #[tokio::test]
    async fn a_restart_restores_the_same_song_at_the_same_position_paused() {
        let (store, account) = new_store().await;
        {
            let h = Harness::with(store.clone(), account.clone(), &[]).await;
            let (token, _) = h.play_album(1).await;
            h.send(BackendEvent::Position {
                token,
                position_ms: 42_000,
                duration_ms: Some(200_000),
            })
            .await;
            h.send(BackendEvent::Paused(true)).await;
        }

        let h = Harness::with(store, account, &[]).await;

        let calls = h.take_calls();
        let [Call::Load { current, next, .. }] = calls.as_slice() else {
            panic!("expected one load, got {calls:?}");
        };
        assert_eq!(
            calls,
            [load(
                (current.0, "s1"),
                Some((next.as_ref().unwrap().0, "s2")),
                42_000,
                true
            )]
        );
        let state = h.state();
        assert_eq!(h.current().as_deref(), Some("s1"));
        assert_eq!(state.position_ms, 42_000);
        assert!(state.paused);
        assert_eq!(state.queue.source.len(), 4);
    }

    #[tokio::test]
    async fn a_restore_brings_back_a_mixed_queue_without_deleted_songs() {
        let (store, account) = new_store().await;
        let local = store.local_account().await.unwrap();
        let r = |account, id: &str| TrackRef {
            account,
            id: id.into(),
        };
        let refs = vec![
            r(local, "l0"),
            r(account.id, "s1"),
            r(local, "gone"),
            r(account.id, "s2"),
        ];
        let saved = PlayQueue::<TrackRef>::default().start(
            refs,
            Some(1),
            None,
            &mut rand::make_rng::<StdRng>(),
        );
        store.save_queue(&saved, 9_000).await.unwrap();

        let h = Harness::with(store, account, &[]).await;

        let state = h.state();
        let restored: Vec<TrackRef> = state
            .queue
            .flat()
            .iter()
            .map(|e| e.item.track_ref())
            .collect();
        assert_eq!(
            restored,
            [r(local, "l0"), r(h.jellyfin, "s1"), r(h.jellyfin, "s2")]
        );
        assert_eq!(h.current().as_deref(), Some("s1"));
        assert_eq!(state.position_ms, 9_000);
    }

    #[tokio::test]
    async fn a_restored_song_of_an_account_not_signed_in_yet_loads_on_resume() {
        let (store, account) = new_store().await;
        let r = |id: &str| TrackRef {
            account: account.id,
            id: id.into(),
        };
        let saved = PlayQueue::<TrackRef>::default().start(
            vec![r("s0"), r("s1")],
            Some(1),
            None,
            &mut rand::make_rng::<StdRng>(),
        );
        store.save_queue(&saved, 9_000).await.unwrap();

        let h = Harness::build(store, account, &[], false).await;
        assert_eq!(h.take_calls(), []);
        assert_eq!(h.current().as_deref(), Some("s1"));
        assert_eq!(h.state().position_ms, 9_000);

        h.playability
            .send_replace(Playability::new(true, Some(h.jellyfin), h.local, []));
        h.handle.toggle_play_pause();
        h.handle.settled().await;

        let calls = h.take_calls();
        assert_eq!(songs(&calls), ["load s1 next -"]);
        assert!(matches!(
            calls.as_slice(),
            [Call::Load {
                start_ms: 9_000,
                paused: false,
                ..
            }]
        ));
    }

    #[tokio::test]
    async fn a_corrupt_saved_queue_starts_empty() {
        let (store, account) = new_store().await;
        let r = |id: &str| TrackRef {
            account: account.id,
            id: id.into(),
        };
        let mut corrupt = PlayQueue::<TrackRef>::default().start(
            vec![r("s0"), r("s1")],
            None,
            None,
            &mut rand::make_rng::<StdRng>(),
        );
        corrupt.position = 5;
        store.save_queue(&corrupt, 0).await.unwrap();

        let h = Harness::with(store, account, &[]).await;

        assert_eq!(h.take_calls(), []);
        assert_eq!(h.current(), None);
    }

    #[tokio::test]
    async fn unplayable_songs_are_skipped() {
        let (store, account) = new_store().await;
        let h = Harness::with(store, account, &["s1"]).await;

        h.play_album(0).await;
        h.handle.next();
        h.handle.settled().await;
        assert_eq!(songs(&h.take_calls()), ["load s2 next s3"]);

        h.handle.play(h.album(), Some(1), "Album");
        h.handle.settled().await;
        assert_eq!(h.take_calls(), []);
        assert_eq!(h.current().as_deref(), Some("s2"));
    }

    #[tokio::test]
    async fn the_preload_skips_an_unplayable_song() {
        let (store, account) = new_store().await;
        let h = Harness::with(store, account, &["s1"]).await;

        h.handle.play(h.album(), Some(0), "Album");
        h.handle.settled().await;

        assert_eq!(songs(&h.take_calls()), ["load s0 next s2"]);
    }

    #[tokio::test]
    async fn a_late_advance_to_a_replaced_preload_follows_the_song_that_plays() {
        let h = Harness::new().await;
        let (_, song1) = h.play_album(0).await;
        let song1 = song1.unwrap();

        h.handle.add_to_queue(vec![h.song("x")]);
        h.handle.settled().await;
        let calls = h.take_calls();
        let [Call::SetNext(Some((x_token, x)))] = calls.as_slice() else {
            panic!("expected set_next(x), got {calls:?}");
        };
        assert_eq!(x, "x");

        h.send(BackendEvent::AdvancedToNext { token: song1 }).await;

        assert_eq!(h.current().as_deref(), Some("s1"));
        let added: Vec<_> = h
            .state()
            .queue
            .added
            .iter()
            .map(|e| e.item.track.id.clone())
            .collect();
        assert_eq!(added, ["x"]);
        let calls = h.take_calls();
        let [Call::SetNext(Some((again, x)))] = calls.as_slice() else {
            panic!("expected set_next(x) again, got {calls:?}");
        };
        assert_eq!(x, "x");
        assert_ne!(again, x_token);
    }

    #[tokio::test]
    async fn a_position_with_a_stale_token_is_ignored() {
        let h = Harness::new().await;
        let (old, _) = h.play_album(0).await;
        h.handle.next();
        h.handle.settled().await;
        h.take_calls();

        h.send(BackendEvent::Position {
            token: old,
            position_ms: 30_000,
            duration_ms: Some(200_000),
        })
        .await;
        h.send(BackendEvent::Position {
            token: 9_999,
            position_ms: 40_000,
            duration_ms: Some(200_000),
        })
        .await;

        assert_eq!(h.state().position_ms, 0);
        assert_eq!(h.current().as_deref(), Some("s1"));
    }

    #[tokio::test]
    async fn an_advance_with_an_unknown_token_is_ignored() {
        let h = Harness::new().await;
        let (current, _) = h.play_album(0).await;

        h.send(BackendEvent::AdvancedToNext { token: current })
            .await;
        h.send(BackendEvent::AdvancedToNext { token: 9_999 }).await;

        assert_eq!(h.current().as_deref(), Some("s0"));
        assert_eq!(h.take_calls(), []);
    }

    #[tokio::test]
    async fn the_queue_is_saved_as_it_changes() {
        let (store, account) = new_store().await;
        let h = Harness::with(store.clone(), account.clone(), &[]).await;
        let (_, next) = h.play_album(0).await;
        h.send(BackendEvent::AdvancedToNext {
            token: next.unwrap(),
        })
        .await;

        let saved = store.saved_queue().await.unwrap().unwrap();
        assert_eq!(
            saved.queue.current().map(|e| &e.item),
            Some(&TrackRef {
                account: account.id,
                id: "s1".into()
            })
        );
        assert_eq!(saved.position_ms, 0);
    }

    #[tokio::test]
    async fn the_position_is_saved_every_five_seconds() {
        let (store, account) = new_store().await;
        let h = Harness::with(store.clone(), account.clone(), &[]).await;
        let (token, _) = h.play_album(0).await;
        let position = |ms| BackendEvent::Position {
            token,
            position_ms: ms,
            duration_ms: Some(200_000),
        };
        let saved = || async { store.saved_queue().await.unwrap().unwrap().position_ms };

        h.clock.advance(4_000);
        h.send(position(4_000)).await;
        assert_eq!(saved().await, 0);

        h.clock.advance(1_000);
        h.send(position(5_000)).await;
        assert_eq!(saved().await, 5_000);
    }

    #[tokio::test]
    async fn toggling_play_pause_pauses_and_resumes_the_backend() {
        let h = Harness::new().await;
        h.play_album(0).await;

        h.handle.toggle_play_pause();
        h.handle.settled().await;
        assert!(h.state().paused);
        h.handle.toggle_play_pause();
        h.handle.settled().await;

        assert_eq!(
            h.take_calls(),
            [Call::SetPaused(true), Call::SetPaused(false)]
        );
        assert!(!h.state().paused);
    }

    #[tokio::test]
    async fn skipping_to_an_entry_loads_it() {
        let h = Harness::new().await;
        h.play_album(0).await;
        let uid = h.state().queue.source[2].uid;

        h.handle.skip_to(uid);
        h.handle.settled().await;

        assert_eq!(songs(&h.take_calls()), ["load s2 next s3"]);
    }

    #[tokio::test]
    async fn removing_the_preloaded_song_preloads_the_one_after() {
        let h = Harness::new().await;
        h.play_album(0).await;
        let uid = h.state().queue.source[1].uid;

        h.handle.remove(uid);
        h.handle.settled().await;

        assert_eq!(songs(&h.take_calls()), ["next s2"]);
    }

    #[tokio::test]
    async fn a_song_played_through_is_reported_and_the_end_of_the_queue_pauses() {
        let h = Harness::new().await;
        let (token, _) = h.play_album(3).await;
        h.send(BackendEvent::Position {
            token,
            position_ms: 0,
            duration_ms: Some(200_000),
        })
        .await;

        h.send(BackendEvent::Ended {
            token,
            position_ms: 200_000,
        })
        .await;
        // Reports go out on the reporter's own task.
        for _ in 0..100 {
            if h.reports.sent.lock().unwrap().len() == 2 {
                break;
            }
            tokio::task::yield_now().await;
        }

        assert_eq!(
            *h.reports.sent.lock().unwrap(),
            [
                PlayReport::Started {
                    track_id: "s3".into(),
                    position_ms: 0,
                    is_paused: false
                },
                PlayReport::Stopped {
                    track_id: "s3".into(),
                    position_ms: 200_000,
                    duration_ms: Some(200_000)
                },
            ]
        );
    }

    #[tokio::test]
    async fn the_end_of_the_queue_leaves_the_last_song_paused_at_its_start() {
        let h = Harness::new().await;
        let (token, _) = h.play_album(3).await;

        h.send(BackendEvent::Ended {
            token,
            position_ms: 200_000,
        })
        .await;

        let state = h.state();
        assert_eq!(h.current().as_deref(), Some("s3"));
        assert!(state.paused);
        assert_eq!(state.position_ms, 0);

        h.handle.toggle_play_pause();
        h.handle.settled().await;
        assert_eq!(songs(&h.take_calls()), ["load s3 next -"]);
    }

    #[tokio::test]
    async fn a_failed_song_shows_why() {
        let h = Harness::new().await;
        let (token, _) = h.play_album(0).await;

        h.send(BackendEvent::Failed {
            token,
            reason: "Can't play this song.".into(),
        })
        .await;

        let state = h.state();
        assert_eq!(state.error.as_deref(), Some("Can't play this song."));
        assert!(state.paused);
    }

    #[tokio::test]
    async fn offline_a_play_queues_only_the_downloaded_songs() {
        let h = Harness::new().await;
        h.go_offline(&["s1", "s3"]).await;

        h.handle.play(h.album(), Some(0), "Album");
        h.handle.settled().await;
        assert!(h.take_calls().is_empty());
        assert_eq!(h.current(), None);

        h.handle.play(h.album(), None, "Album");
        h.handle.settled().await;
        assert_eq!(songs(&h.take_calls()), ["load s1 next s3"]);
        let queued: Vec<String> = h
            .state()
            .queue
            .flat()
            .iter()
            .map(|e| e.item.track.id.clone())
            .collect();
        assert_eq!(queued, ["s1", "s3"]);
    }

    #[tokio::test]
    async fn offline_a_song_that_isnt_downloaded_isnt_added_to_the_queue() {
        let h = Harness::new().await;
        h.play_album(0).await;
        h.go_offline(&["s0", "s1"]).await;
        h.take_calls();

        h.handle.add_to_queue(vec![h.song("x")]);
        h.handle.settled().await;

        assert!(h.take_calls().is_empty());
        assert!(h.state().queue.added.is_empty());
    }

    #[tokio::test]
    async fn going_offline_preloads_the_next_downloaded_song() {
        let h = Harness::new().await;
        h.play_album(0).await;

        h.go_offline(&["s0", "s2"]).await;

        assert_eq!(songs(&h.take_calls()), ["next s2"]);
    }

    #[tokio::test]
    async fn a_song_that_fails_offline_skips_to_the_next_playable_one() {
        let h = Harness::new().await;
        let (token, _) = h.play_album(0).await;
        h.go_offline(&["s0", "s3"]).await;
        h.take_calls();

        h.send(BackendEvent::Failed {
            token,
            reason: "Couldn't open the file.".into(),
        })
        .await;

        assert_eq!(songs(&h.take_calls()), ["Stop", "load s3 next -"]);
        assert_eq!(h.current().as_deref(), Some("s3"));
        let state = h.state();
        assert_eq!(state.error, None);
        assert!(!state.paused);
    }

    #[tokio::test]
    async fn a_song_that_failed_online_skips_once_the_app_turns_out_to_be_offline() {
        let h = Harness::new().await;
        let (token, _) = h.play_album(0).await;
        h.send(BackendEvent::Failed {
            token,
            reason: "Couldn't reach the server.".into(),
        })
        .await;
        assert_eq!(songs(&h.take_calls()), ["Stop"]);
        assert!(h.state().error.is_some());

        h.go_offline(&["s2"]).await;

        assert_eq!(songs(&h.take_calls()), ["load s2 next -"]);
        assert_eq!(h.current().as_deref(), Some("s2"));
        assert!(!h.state().paused);
    }

    #[tokio::test]
    async fn a_song_that_fails_offline_with_nothing_else_to_play_keeps_its_error() {
        let h = Harness::new().await;
        let (token, _) = h.play_album(0).await;
        h.go_offline(&["s0"]).await;
        h.take_calls();

        h.send(BackendEvent::Failed {
            token,
            reason: "Couldn't open the file.".into(),
        })
        .await;

        assert_eq!(songs(&h.take_calls()), ["Stop"]);
        assert_eq!(h.state().error.as_deref(), Some("Couldn't open the file."));
    }

    #[tokio::test]
    async fn volume_and_replay_gain_go_to_the_backend() {
        let h = Harness::new().await;
        h.handle.set_volume(40);
        h.handle.set_replay_gain(ReplayGain::Track);
        h.handle.settled().await;

        assert_eq!(
            h.take_calls(),
            [Call::SetVolume(40), Call::SetReplayGain(ReplayGain::Track)]
        );
        assert_eq!(h.state().volume, 40);
    }

    #[tokio::test]
    async fn repeat_all_with_one_song_preloads_it_again() {
        let h = Harness::new().await;
        h.handle.play(vec![h.song("s0")], Some(0), "Single");
        h.handle.settled().await;
        assert_eq!(songs(&h.take_calls()), ["load s0 next -"]);

        h.handle.cycle_repeat();
        h.handle.settled().await;

        assert_eq!(songs(&h.take_calls()), ["next s0"]);
    }

    #[tokio::test]
    async fn repeat_all_with_one_song_starts_it_again_when_it_ends() {
        let h = Harness::new().await;
        h.handle.play(vec![h.song("s0")], Some(0), "Single");
        h.handle.settled().await;
        let calls = h.take_calls();
        let [Call::Load { current, .. }] = calls.as_slice() else {
            panic!("expected one load, got {calls:?}");
        };
        h.handle.cycle_repeat();
        h.handle.settled().await;
        h.take_calls();
        // The backend ended without taking the preload.
        h.send(BackendEvent::Ended {
            token: current.0,
            position_ms: 200_000,
        })
        .await;

        assert_eq!(songs(&h.take_calls()), ["load s0 next s0"]);
        assert!(!h.state().paused);
    }

    #[tokio::test]
    async fn a_play_stopped_by_a_sign_out_is_kept_for_the_account_that_played_it() {
        let h = Harness::new().await;
        let (token, _) = h.play_album(0).await;
        h.send(BackendEvent::Position {
            token,
            position_ms: 0,
            duration_ms: Some(200_000),
        })
        .await;
        h.send(BackendEvent::Position {
            token,
            position_ms: 190_000,
            duration_ms: Some(200_000),
        })
        .await;
        h.online.send_replace(false);

        h.sign_out().await;
        h.handle.shutdown().await;

        assert_eq!(pending_ids(&h.store, h.jellyfin).await, ["s0"]);
    }

    #[tokio::test]
    async fn a_sign_out_stops_the_song_but_keeps_the_queue_and_its_position() {
        let h = Harness::new().await;
        let (token, _) = h.play_album(0).await;
        h.send(BackendEvent::Position {
            token,
            position_ms: 3_000,
            duration_ms: Some(200_000),
        })
        .await;

        h.sign_out().await;

        assert_eq!(h.take_calls(), [Call::Stop]);
        assert_eq!(h.current().as_deref(), Some("s0"));
        assert_eq!(h.state().queue.source.len(), 4);
        assert!(h.state().paused);
        let saved = h.store.saved_queue().await.unwrap().unwrap();
        assert_eq!(saved.position_ms, 3_000);
        assert_eq!(saved.queue.source.len(), 4);
    }

    #[tokio::test]
    async fn a_sign_in_keeps_the_queue() {
        let h = Harness::new().await;
        h.handle.play(
            vec![h.local_song("l0"), h.local_song("l1")],
            Some(0),
            "Local",
        );
        h.handle.settled().await;
        h.take_calls();
        let other_id = add_account(&h.store, "other").await;
        let other = h.store.account(other_id).await.unwrap().unwrap();

        h.account.send_replace(Some(other));
        h.playability
            .send_replace(Playability::new(true, Some(other_id), h.local, []));
        h.handle.settled().await;

        assert_eq!(h.take_calls(), []);
        assert_eq!(h.current().as_deref(), Some("l0"));
        assert!(!h.state().paused);
    }

    #[tokio::test]
    async fn a_mixed_queue_preloads_across_sources() {
        let h = Harness::new().await;
        let (local, jellyfin) = (h.local_song("l0"), h.song("s0"));
        h.handle
            .play(vec![local, jellyfin, h.local_song("l1")], Some(0), "Mix");
        h.handle.settled().await;
        let calls = h.take_calls();
        let [Call::Load { next, .. }] = calls.as_slice() else {
            panic!("expected one load, got {calls:?}");
        };
        assert_eq!(songs(&calls), ["load l0 next s0"]);

        h.send(BackendEvent::AdvancedToNext {
            token: next.as_ref().unwrap().0,
        })
        .await;

        assert_eq!(h.current().as_deref(), Some("s0"));
        assert_eq!(songs(&h.take_calls()), ["next l1"]);
    }

    #[tokio::test]
    async fn after_a_sign_out_jellyfin_songs_are_skipped() {
        let h = Harness::new().await;
        h.handle.play(
            vec![h.local_song("l0"), h.song("s0"), h.local_song("l1")],
            Some(0),
            "Mix",
        );
        h.handle.settled().await;
        h.take_calls();

        h.sign_out().await;
        assert_eq!(songs(&h.take_calls()), ["next l1"]);

        h.handle.next();
        h.handle.settled().await;
        assert_eq!(h.current().as_deref(), Some("l1"));

        h.handle.add_to_queue(vec![h.song("x")]);
        h.handle.settled().await;
        assert!(h.state().queue.added.is_empty());
    }

    #[tokio::test]
    async fn offline_local_songs_still_play() {
        let h = Harness::new().await;
        h.go_offline(&[]).await;

        h.handle
            .play(vec![h.song("s0"), h.local_song("l0")], None, "Mix");
        h.handle.settled().await;

        assert_eq!(songs(&h.take_calls()), ["load l0 next -"]);
    }

    #[tokio::test]
    async fn a_local_song_sends_no_play_report_and_keeps_no_pending_play() {
        let h = Harness::new().await;
        h.online.send_replace(false);
        h.handle.play(vec![h.local_song("l0")], Some(0), "Local");
        h.handle.settled().await;
        let calls = h.take_calls();
        let [Call::Load { current, .. }] = calls.as_slice() else {
            panic!("expected one load, got {calls:?}");
        };
        let token = current.0;
        h.send(BackendEvent::Position {
            token,
            position_ms: 190_000,
            duration_ms: Some(200_000),
        })
        .await;
        h.send(BackendEvent::Ended {
            token,
            position_ms: 200_000,
        })
        .await;
        h.online.send_replace(true);
        h.handle.shutdown().await;

        assert_eq!(*h.reports.sent.lock().unwrap(), []);
        assert!(pending_ids(&h.store, h.local).await.is_empty());
        assert!(pending_ids(&h.store, h.jellyfin).await.is_empty());
    }

    #[tokio::test]
    async fn shutdown_saves_stops_and_sends_every_report_then_ignores_commands() {
        let (store, account) = new_store().await;
        let h = Harness::with(store.clone(), account.clone(), &[]).await;
        let (token, _) = h.play_album(0).await;
        h.send(BackendEvent::Position {
            token,
            position_ms: 7_000,
            duration_ms: Some(200_000),
        })
        .await;

        h.handle.shutdown().await;

        assert_eq!(h.take_calls(), [Call::Stop, Call::Released]);
        assert_eq!(
            *h.reports.sent.lock().unwrap(),
            [
                PlayReport::Started {
                    track_id: "s0".into(),
                    position_ms: 7_000,
                    is_paused: false
                },
                PlayReport::Stopped {
                    track_id: "s0".into(),
                    position_ms: 7_000,
                    duration_ms: Some(200_000)
                },
            ]
        );
        let saved = store.saved_queue().await.unwrap().unwrap();
        assert_eq!(saved.position_ms, 7_000);
        assert!(h.state().paused);

        h.handle.play(h.album(), Some(1), "Album");
        h.handle.settled().await;
        h.handle.shutdown().await;
        assert_eq!(h.take_calls(), []);
    }
}
