//! Audio playback through libmpv.
// The app starts using this backend once playback is wired in.
#![allow(dead_code)]

use std::ffi::{CStr, CString, c_char, c_int};
use std::os::unix::ffi::OsStringExt;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use libmpv2::{Format, Mpv};
use libmpv2_sys as sys;
use lira_core::model::Secret;
use lira_core::server::{AudioBackend, BackendEvent, EntryToken, Location, ReplayGain};
use tokio::sync::mpsc::UnboundedSender;

/// The oldest mpv whose client API (2.x) libmpv2 speaks.
const MIN_VERSION: (u32, u32) = (0, 35);

const OPTIONS: &[(&str, &str)] = &[
    ("vid", "no"),
    ("audio-display", "no"),
    ("ytdl", "no"),
    ("idle", "yes"),
    ("gapless-audio", "weak"),
    ("cache", "yes"),
    ("demuxer-max-bytes", "64MiB"),
    ("audio-client-name", "lira"),
    ("replaygain", "album"),
    ("replaygain-clip", "no"),
];

const POSITION_INTERVAL: Duration = Duration::from_millis(250);

const TIME_POS: u64 = 1;
const DURATION: u64 = 2;
const PAUSE: u64 = 3;

/// Why mpv could not be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    TooOld { found: String },
    Failed(String),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::TooOld { found } => write!(
                f,
                "mpv {}.{} or newer is needed (found {found}).",
                MIN_VERSION.0, MIN_VERSION.1
            ),
            StartError::Failed(reason) => write!(f, "Couldn't start mpv: {reason}."),
        }
    }
}

impl std::error::Error for StartError {}

/// Plays audio with libmpv on a thread of its own, keeping the current song and the preloaded next one in
/// mpv's playlist for gapless playback.
pub struct MpvBackend {
    inputs: mpsc::Sender<Input>,
    thread: Option<JoinHandle<()>>,
}

impl MpvBackend {
    pub fn new(events: UnboundedSender<BackendEvent>) -> Result<Self, StartError> {
        Self::with_options(events, &[])
    }

    /// Like `new`, with mpv options set after the default ones.
    fn with_options(
        events: UnboundedSender<BackendEvent>,
        extra: &'static [(&'static str, &'static str)],
    ) -> Result<Self, StartError> {
        let (inputs, inputs_rx) = mpsc::channel();
        let (ready, ready_rx) = mpsc::sync_channel(1);
        let wake = inputs.clone();
        let thread = thread::Builder::new()
            .name("mpv".into())
            .spawn(move || {
                let mut mpv = match start(extra) {
                    Ok(mpv) => mpv,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                mpv.set_wakeup_callback(move || {
                    let _ = wake.send(Input::Wakeup);
                });
                let _ = ready.send(Ok(()));
                let mut port = MpvPort(mpv);
                run(&mut port, inputs_rx, Engine::new(events));
                // The callback must be gone before libmpv2 frees it, or mpv could call it while shutting down.
                unsafe {
                    sys::mpv_set_wakeup_callback(port.0.ctx.as_ptr(), None, std::ptr::null_mut())
                };
            })
            .map_err(|e| StartError::Failed(e.to_string()))?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                inputs,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                tracing::error!(%error, "mpv didn't start");
                let _ = thread.join();
                Err(error)
            }
            Err(_) => {
                let _ = thread.join();
                Err(StartError::Failed("the mpv thread stopped".into()))
            }
        }
    }

    fn send(&self, command: Command) {
        let _ = self.inputs.send(Input::Command(command));
    }
}

impl Drop for MpvBackend {
    fn drop(&mut self) {
        let _ = self.inputs.send(Input::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl AudioBackend for MpvBackend {
    fn load(
        &mut self,
        current: (EntryToken, Location),
        next: Option<(EntryToken, Location)>,
        start_ms: u64,
        paused: bool,
    ) {
        self.send(Command::Load {
            current: Media::new(current),
            next: next.map(Media::new),
            start_ms,
            paused,
        });
    }

    fn set_next(&mut self, next: Option<(EntryToken, Location)>) {
        self.send(Command::SetNext(next.map(Media::new)));
    }

    fn set_paused(&mut self, paused: bool) {
        self.send(Command::SetPaused(paused));
    }

    fn seek(&mut self, position_ms: u64) {
        self.send(Command::Seek(position_ms));
    }

    fn stop(&mut self) {
        self.send(Command::Stop);
    }

    fn set_volume(&mut self, percent: u8) {
        self.send(Command::SetVolume(percent));
    }

    fn set_replay_gain(&mut self, mode: ReplayGain) {
        self.send(Command::SetReplayGain(mode));
    }
}

fn start(extra: &[(&str, &str)]) -> Result<Mpv, StartError> {
    let mpv = Mpv::with_initializer(|init| {
        for (name, value) in OPTIONS.iter().chain(extra) {
            init.set_option(name, *value)?;
        }
        Ok(())
    })
    .map_err(|error| match error {
        libmpv2::Error::VersionMismatch { loaded, .. } if loaded >> 16 < 2 => StartError::TooOld {
            found: format!("client API {}.{}", loaded >> 16, loaded & 0xffff),
        },
        error => StartError::Failed(describe(error)),
    })?;
    let version: String = mpv
        .get_property("mpv-version")
        .map_err(|e| StartError::Failed(describe(e)))?;
    if parse_version(&version).is_some_and(|v| v < MIN_VERSION) {
        return Err(StartError::TooOld { found: version });
    }
    for (name, format, id) in [
        ("time-pos", Format::Double, TIME_POS),
        ("duration", Format::Double, DURATION),
        ("pause", Format::Flag, PAUSE),
    ] {
        mpv.observe_property(name, format, id)
            .map_err(|e| StartError::Failed(describe(e)))?;
    }
    Ok(mpv)
}

/// `(major, minor)` from an `mpv-version` value such as "mpv v0.38.0" or "mpv 0.37.0-dirty".
fn parse_version(version: &str) -> Option<(u32, u32)> {
    let number = version.strip_prefix("mpv ")?.trim_start_matches('v');
    let mut parts = number.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor: String = parts
        .next()?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    Some((major, minor.parse().ok()?))
}

fn describe(error: libmpv2::Error) -> String {
    match error {
        libmpv2::Error::Raw(code) => sys::mpv_error_str(code).to_owned(),
        error => error.to_string(),
    }
}

/// Handles commands and mpv events in arrival order until told to quit.
fn run(port: &mut MpvPort, inputs: mpsc::Receiver<Input>, mut engine: Engine) {
    while let Ok(input) = inputs.recv() {
        // Events mpv queued before this input happened before it.
        if !drain(port, &mut engine) {
            return;
        }
        match input {
            Input::Wakeup => {}
            Input::Command(command) => engine.command(port, command),
            Input::Quit => return,
        }
    }
}

/// Handles every queued mpv event; false once mpv shut down.
fn drain(port: &mut MpvPort, engine: &mut Engine) -> bool {
    loop {
        let event = unsafe { &*sys::mpv_wait_event(port.0.ctx.as_ptr(), 0.0) };
        match event.event_id {
            sys::mpv_event_id_MPV_EVENT_NONE => return true,
            sys::mpv_event_id_MPV_EVENT_SHUTDOWN => {
                tracing::error!("mpv shut down");
                return false;
            }
            _ => {
                if let Some(event) = unsafe { translate(event) } {
                    engine.event(port, event, Instant::now());
                }
            }
        }
    }
}

/// # Safety
/// `event` must come from `mpv_wait_event` and be read before the next call to it.
unsafe fn translate(event: &sys::mpv_event) -> Option<MpvEvent> {
    match event.event_id {
        sys::mpv_event_id_MPV_EVENT_START_FILE => {
            let data = unsafe { &*(event.data as *const sys::mpv_event_start_file) };
            Some(MpvEvent::StartFile {
                entry_id: data.playlist_entry_id,
            })
        }
        sys::mpv_event_id_MPV_EVENT_END_FILE => {
            let data = unsafe { &*(event.data as *const sys::mpv_event_end_file) };
            Some(MpvEvent::EndFile {
                entry_id: data.playlist_entry_id,
                reason: EndReason::from_raw(data.reason, data.error),
            })
        }
        sys::mpv_event_id_MPV_EVENT_FILE_LOADED => Some(MpvEvent::FileLoaded),
        sys::mpv_event_id_MPV_EVENT_PROPERTY_CHANGE => {
            let property = unsafe { &*(event.data as *const sys::mpv_event_property) };
            let double = || {
                (property.format == sys::mpv_format_MPV_FORMAT_DOUBLE)
                    .then(|| unsafe { *(property.data as *const f64) })
            };
            match event.reply_userdata {
                TIME_POS => Some(MpvEvent::TimePos(double())),
                DURATION => Some(MpvEvent::Duration(double())),
                PAUSE if property.format == sys::mpv_format_MPV_FORMAT_FLAG => Some(
                    MpvEvent::Pause(unsafe { *(property.data as *const c_int) } != 0),
                ),
                _ => None,
            }
        }
        _ => None,
    }
}

enum Input {
    Command(Command),
    /// mpv has queued events.
    Wakeup,
    Quit,
}

enum Command {
    Load {
        current: Media,
        next: Option<Media>,
        start_ms: u64,
        paused: bool,
    },
    SetNext(Option<Media>),
    SetPaused(bool),
    Seek(u64),
    Stop,
    SetVolume(u8),
    SetReplayGain(ReplayGain),
}

/// One entry to hand to mpv.
struct Media {
    token: EntryToken,
    /// A URL or a file path.
    target: Vec<u8>,
    /// The `http-header-fields` value; holds the access token.
    header_fields: Option<Secret>,
}

impl Media {
    fn new((token, location): (EntryToken, Location)) -> Self {
        match location {
            Location::Stream { url, headers } => Self {
                token,
                target: url.into_bytes(),
                header_fields: (!headers.is_empty()).then(|| {
                    let fields: Vec<String> =
                        headers.iter().map(|(n, v)| format!("{n}: {v}")).collect();
                    Secret::new(fields.join(","))
                }),
            },
            Location::File(path) => Self {
                token,
                target: path.into_os_string().into_vec(),
                header_fields: None,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum MpvEvent {
    StartFile { entry_id: i64 },
    EndFile { entry_id: i64, reason: EndReason },
    FileLoaded,
    TimePos(Option<f64>),
    Duration(Option<f64>),
    Pause(bool),
}

#[derive(Debug, Clone, PartialEq)]
enum EndReason {
    Eof,
    Error(String),
    /// Stopped, replaced or removed by a command.
    Other,
}

impl EndReason {
    fn from_raw(reason: sys::mpv_end_file_reason, error: c_int) -> Self {
        match reason {
            sys::mpv_end_file_reason_MPV_END_FILE_REASON_EOF => EndReason::Eof,
            sys::mpv_end_file_reason_MPV_END_FILE_REASON_ERROR => EndReason::Error(format!(
                "Couldn't play this song: {}.",
                sys::mpv_error_str(error)
            )),
            _ => EndReason::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoadMode {
    Replace,
    Append,
    /// Appends, and starts it when mpv is idle because the current entry already ended.
    AppendPlay,
}

impl LoadMode {
    fn flag(self) -> &'static CStr {
        match self {
            LoadMode::Replace => c"replace",
            LoadMode::Append => c"append",
            LoadMode::AppendPlay => c"append-play",
        }
    }
}

/// The mpv operations the engine needs.
trait Port {
    /// Adds `media` to mpv's playlist and returns its playlist entry id.
    fn load_file(&mut self, media: &Media, mode: LoadMode, start_ms: u64) -> Result<i64, String>;
    /// The playlist index of entry `entry_id`, if it is still in the playlist.
    fn index_of(&self, entry_id: i64) -> Option<i64>;
    fn remove(&mut self, index: i64);
    /// Removes every entry but the one mpv plays or has picked to play next, in one step on mpv's side.
    fn clear(&mut self);
    /// False when the file can't be seeked yet.
    fn seek(&mut self, position_ms: u64) -> bool;
    fn stop(&mut self);
    fn set_paused(&mut self, paused: bool);
    fn set_volume(&mut self, percent: u8);
    fn set_replay_gain(&mut self, mode: ReplayGain);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    id: i64,
    token: EntryToken,
}

/// Keeps mpv's playlist in step with the coordinator and turns mpv events into backend events.
struct Engine {
    events: UnboundedSender<BackendEvent>,
    current: Option<Entry>,
    /// Entries after the current one in mpv's playlist, in order: one, or two while an advance is pending.
    upcoming: Vec<Entry>,
    /// mpv started the current entry, so property changes are about it.
    started: bool,
    /// `Ended` was sent for the current entry.
    ended: bool,
    position_ms: u64,
    duration_ms: Option<u64>,
    last_position_sent: Option<Instant>,
    pending_seek: Option<u64>,
}

impl Engine {
    fn new(events: UnboundedSender<BackendEvent>) -> Self {
        Self {
            events,
            current: None,
            upcoming: Vec::new(),
            started: false,
            ended: false,
            position_ms: 0,
            duration_ms: None,
            last_position_sent: None,
            pending_seek: None,
        }
    }

    fn command(&mut self, port: &mut impl Port, command: Command) {
        match command {
            Command::Load {
                current,
                next,
                start_ms,
                paused,
            } => {
                port.set_paused(paused);
                self.reset();
                match port.load_file(&current, LoadMode::Replace, start_ms) {
                    Ok(id) => {
                        self.current = Some(Entry {
                            id,
                            token: current.token,
                        })
                    }
                    Err(reason) => {
                        port.stop();
                        self.send(BackendEvent::Failed {
                            token: current.token,
                            reason,
                        });
                        return;
                    }
                }
                self.position_ms = start_ms;
                if let Some(next) = next {
                    self.preload(port, next, LoadMode::Append);
                }
            }
            Command::SetNext(next) => {
                if self.current.is_none() || self.ended {
                    return;
                }
                // Atomic in mpv, so an advance racing this command keeps the entry mpv moved to; its
                // start-file event is then still queued.
                port.clear();
                self.upcoming.retain(|e| port.index_of(e.id).is_some());
                if let Some(next) = next {
                    self.preload(port, next, LoadMode::AppendPlay);
                }
            }
            Command::SetPaused(paused) => port.set_paused(paused),
            Command::Seek(position_ms) => {
                if self.current.is_none() {
                    return;
                }
                self.pending_seek = (!port.seek(position_ms)).then_some(position_ms);
                self.position_ms = position_ms;
                self.last_position_sent = None;
            }
            Command::Stop => {
                port.stop();
                self.reset();
            }
            Command::SetVolume(percent) => port.set_volume(percent),
            Command::SetReplayGain(mode) => port.set_replay_gain(mode),
        }
    }

    fn event(&mut self, port: &mut impl Port, event: MpvEvent, now: Instant) {
        match event {
            MpvEvent::StartFile { entry_id } => {
                if self.current.is_some_and(|c| c.id == entry_id) {
                    self.started = true;
                    return;
                }
                let Some(index) = self.upcoming.iter().position(|e| e.id == entry_id) else {
                    return;
                };
                let entry = self.upcoming[index];
                let skipped: Vec<Entry> = self.upcoming.drain(..=index).collect();
                self.send(BackendEvent::AdvancedToNext { token: entry.token });
                let played = self.current.replace(entry);
                for old in played.iter().chain(&skipped[..index]) {
                    if let Some(index) = port.index_of(old.id) {
                        port.remove(index);
                    }
                }
                self.started = true;
                self.ended = false;
                self.position_ms = 0;
                self.duration_ms = None;
                self.last_position_sent = None;
                self.pending_seek = None;
            }
            MpvEvent::EndFile { entry_id, reason } => {
                let is_current = self.current.is_some_and(|c| c.id == entry_id);
                match reason {
                    EndReason::Error(reason) => {
                        let token = self
                            .current
                            .iter()
                            .chain(&self.upcoming)
                            .find(|e| e.id == entry_id)
                            .map(|e| e.token);
                        if let Some(token) = token {
                            self.ended |= is_current && self.upcoming.is_empty();
                            self.send(BackendEvent::Failed { token, reason });
                        }
                    }
                    EndReason::Eof if is_current && self.upcoming.is_empty() && !self.ended => {
                        self.ended = true;
                        let position_ms = self.duration_ms.unwrap_or(0).max(self.position_ms);
                        let token = self.current.map(|c| c.token).unwrap_or_default();
                        self.send(BackendEvent::Ended { token, position_ms });
                    }
                    _ => {}
                }
            }
            MpvEvent::FileLoaded => {
                if let Some(position_ms) = self.pending_seek.take() {
                    port.seek(position_ms);
                }
            }
            MpvEvent::TimePos(Some(seconds)) => {
                let Some(current) = self.current.filter(|_| self.started && !self.ended) else {
                    return;
                };
                self.position_ms = to_ms(seconds);
                if self
                    .last_position_sent
                    .is_some_and(|at| now.duration_since(at) < POSITION_INTERVAL)
                {
                    return;
                }
                self.last_position_sent = Some(now);
                self.send(BackendEvent::Position {
                    token: current.token,
                    position_ms: self.position_ms,
                    duration_ms: self.duration_ms,
                });
            }
            MpvEvent::TimePos(None) => {}
            MpvEvent::Duration(seconds) => {
                if self.started {
                    self.duration_ms = seconds.map(to_ms);
                }
            }
            MpvEvent::Pause(paused) => self.send(BackendEvent::Paused(paused)),
        }
    }

    fn preload(&mut self, port: &mut impl Port, media: Media, mode: LoadMode) {
        match port.load_file(&media, mode, 0) {
            Ok(id) => self.upcoming.push(Entry {
                id,
                token: media.token,
            }),
            // Without a preload the current song ends with `Ended` and the coordinator loads the next one.
            Err(error) => tracing::warn!(%error, "couldn't preload the next song"),
        }
    }

    fn reset(&mut self) {
        self.current = None;
        self.upcoming.clear();
        self.started = false;
        self.ended = false;
        self.position_ms = 0;
        self.duration_ms = None;
        self.last_position_sent = None;
        self.pending_seek = None;
    }

    fn send(&self, event: BackendEvent) {
        let _ = self.events.send(event);
    }
}

fn to_ms(seconds: f64) -> u64 {
    (seconds.max(0.0) * 1000.0).round() as u64
}

struct MpvPort(Mpv);

impl MpvPort {
    fn get_i64(&self, name: &str) -> Option<i64> {
        self.0.get_property::<i64>(name).ok()
    }

    fn command(&self, name: &str, args: &[&str]) -> bool {
        match self.0.command(name, args) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(
                    command = name,
                    error = describe(error),
                    "mpv command failed"
                );
                false
            }
        }
    }

    fn set(&self, name: &str, value: &str) {
        if let Err(error) = self.0.set_property(name, value) {
            tracing::warn!(
                property = name,
                error = describe(error),
                "couldn't set an mpv property"
            );
        }
    }
}

impl Port for MpvPort {
    fn load_file(&mut self, media: &Media, mode: LoadMode, start_ms: u64) -> Result<i64, String> {
        let unplayable = || "This song's location can't be played.".to_string();
        let url = CString::new(media.target.clone()).map_err(|_| unplayable())?;
        let header_fields = media
            .header_fields
            .as_ref()
            .map(|h| CString::new(h.expose()))
            .transpose()
            .map_err(|_| unplayable())?;
        let start = (start_ms > 0)
            .then(|| CString::new(format!("{:.3}", start_ms as f64 / 1000.0)))
            .transpose()
            .map_err(|_| unplayable())?;

        let mut option_keys: Vec<*mut c_char> = Vec::new();
        let mut option_values: Vec<sys::mpv_node> = Vec::new();
        if let Some(value) = &header_fields {
            option_keys.push(c"http-header-fields".as_ptr().cast_mut());
            option_values.push(string_node(value));
        }
        if let Some(value) = &start {
            option_keys.push(c"start".as_ptr().cast_mut());
            option_values.push(string_node(value));
        }
        let mut options = sys::mpv_node_list {
            num: option_values.len() as c_int,
            values: option_values.as_mut_ptr(),
            keys: option_keys.as_mut_ptr(),
        };
        let mut keys: Vec<*mut c_char> = [c"name", c"url", c"flags", c"options"]
            .iter()
            .map(|k| k.as_ptr().cast_mut())
            .collect();
        let mut values = vec![
            string_node(c"loadfile"),
            string_node(&url),
            string_node(mode.flag()),
            sys::mpv_node {
                u: sys::mpv_node__bindgen_ty_1 { list: &mut options },
                format: sys::mpv_format_MPV_FORMAT_NODE_MAP,
            },
        ];
        let mut args_list = sys::mpv_node_list {
            num: values.len() as c_int,
            values: values.as_mut_ptr(),
            keys: keys.as_mut_ptr(),
        };
        let mut args = sys::mpv_node {
            u: sys::mpv_node__bindgen_ty_1 {
                list: &mut args_list,
            },
            format: sys::mpv_format_MPV_FORMAT_NODE_MAP,
        };
        let mut result = std::mem::MaybeUninit::<sys::mpv_node>::zeroed();
        // mpv copies the arguments; every pointer in `args` outlives the call.
        let code =
            unsafe { sys::mpv_command_node(self.0.ctx.as_ptr(), &mut args, result.as_mut_ptr()) };
        if code < 0 {
            return Err(format!(
                "Couldn't play this song: {}.",
                sys::mpv_error_str(code)
            ));
        }
        let mut result = unsafe { result.assume_init() };
        let id = unsafe { entry_id(&result) };
        unsafe { sys::mpv_free_node_contents(&mut result) };
        id.ok_or_else(|| "mpv didn't name the loaded entry.".to_string())
    }

    fn index_of(&self, entry_id: i64) -> Option<i64> {
        let count = self.get_i64("playlist-count")?;
        (0..count).find(|i| self.get_i64(&format!("playlist/{i}/id")) == Some(entry_id))
    }

    fn remove(&mut self, index: i64) {
        self.command("playlist-remove", &[&index.to_string()]);
    }

    fn clear(&mut self) {
        self.command("playlist-clear", &[]);
    }

    fn seek(&mut self, position_ms: u64) -> bool {
        let seconds = format!("{:.3}", position_ms as f64 / 1000.0);
        self.0.command("seek", &[&seconds, "absolute"]).is_ok()
    }

    fn stop(&mut self) {
        self.command("stop", &[]);
    }

    fn set_paused(&mut self, paused: bool) {
        self.set("pause", if paused { "yes" } else { "no" });
    }

    fn set_volume(&mut self, percent: u8) {
        self.set("volume", &percent.to_string());
    }

    fn set_replay_gain(&mut self, mode: ReplayGain) {
        let value = match mode {
            ReplayGain::Off => "no",
            ReplayGain::Track => "track",
            ReplayGain::Album => "album",
        };
        self.set("replaygain", value);
    }
}

fn string_node(value: &CStr) -> sys::mpv_node {
    sys::mpv_node {
        u: sys::mpv_node__bindgen_ty_1 {
            string: value.as_ptr().cast_mut(),
        },
        format: sys::mpv_format_MPV_FORMAT_STRING,
    }
}

/// # Safety
/// `result` must be a node filled in by `mpv_command_node`.
unsafe fn entry_id(result: &sys::mpv_node) -> Option<i64> {
    if result.format != sys::mpv_format_MPV_FORMAT_NODE_MAP {
        return None;
    }
    let list = unsafe { &*result.u.list };
    (0..list.num as usize).find_map(|i| {
        let key = unsafe { CStr::from_ptr(*list.keys.add(i)) };
        let value = unsafe { &*list.values.add(i) };
        if key == c"playlist_entry_id" && value.format == sys::mpv_format_MPV_FORMAT_INT64 {
            Some(unsafe { value.u.int64 })
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Call {
        Load {
            token: EntryToken,
            mode: LoadMode,
            start_ms: u64,
        },
        Remove(i64),
        Clear,
        Seek(u64),
        Stop,
        Paused(bool),
    }

    #[derive(Default)]
    struct FakePort {
        calls: Vec<Call>,
        /// `(entry id, mpv plays it or picked it to play next)` in playlist order.
        playlist: Vec<(i64, bool)>,
        last_id: i64,
        seekable: bool,
    }

    impl FakePort {
        fn activate(&mut self, id: i64) {
            for (entry, active) in &mut self.playlist {
                *active = *entry == id;
            }
        }

        fn ids(&self) -> Vec<i64> {
            self.playlist.iter().map(|(id, _)| *id).collect()
        }
    }

    impl Port for FakePort {
        fn load_file(
            &mut self,
            media: &Media,
            mode: LoadMode,
            start_ms: u64,
        ) -> Result<i64, String> {
            self.calls.push(Call::Load {
                token: media.token,
                mode,
                start_ms,
            });
            if media.target == b"broken" {
                return Err("broken".into());
            }
            if mode == LoadMode::Replace {
                self.playlist.clear();
            }
            self.last_id += 1;
            self.playlist
                .push((self.last_id, mode == LoadMode::Replace));
            Ok(self.last_id)
        }

        fn index_of(&self, entry_id: i64) -> Option<i64> {
            let index = self.playlist.iter().position(|(id, _)| *id == entry_id)?;
            Some(index as i64)
        }

        fn remove(&mut self, index: i64) {
            let (id, _) = self.playlist.remove(index as usize);
            self.calls.push(Call::Remove(id));
        }

        fn clear(&mut self) {
            self.playlist.retain(|(_, active)| *active);
            self.calls.push(Call::Clear);
        }

        fn seek(&mut self, position_ms: u64) -> bool {
            self.calls.push(Call::Seek(position_ms));
            self.seekable
        }

        fn stop(&mut self) {
            self.playlist.clear();
            self.calls.push(Call::Stop);
        }

        fn set_paused(&mut self, paused: bool) {
            self.calls.push(Call::Paused(paused));
        }

        fn set_volume(&mut self, _percent: u8) {}

        fn set_replay_gain(&mut self, _mode: ReplayGain) {}
    }

    struct Harness {
        engine: Engine,
        port: FakePort,
        events: UnboundedReceiver<BackendEvent>,
        now: Instant,
    }

    fn media(token: EntryToken) -> Media {
        Media::new((
            token,
            Location::File(PathBuf::from(format!("/{token}.flac"))),
        ))
    }

    impl Harness {
        fn new() -> Self {
            let (tx, events) = unbounded_channel();
            Self {
                engine: Engine::new(tx),
                port: FakePort {
                    seekable: true,
                    ..FakePort::default()
                },
                events,
                now: Instant::now(),
            }
        }

        fn command(&mut self, command: Command) {
            self.engine.command(&mut self.port, command);
        }

        fn event(&mut self, event: MpvEvent) {
            self.engine.event(&mut self.port, event, self.now);
        }

        fn later(&mut self, ms: u64) {
            self.now += Duration::from_millis(ms);
        }

        /// Loads tokens 1 (entry 1, started) and 2 (entry 2, preloaded).
        fn playing_with_next(&mut self) {
            self.command(Command::Load {
                current: media(1),
                next: Some(media(2)),
                start_ms: 0,
                paused: false,
            });
            self.event(MpvEvent::StartFile { entry_id: 1 });
            self.port.calls.clear();
        }

        fn take(&mut self) -> Vec<BackendEvent> {
            let mut out = Vec::new();
            while let Ok(event) = self.events.try_recv() {
                out.push(event);
            }
            out
        }
    }

    fn position(token: EntryToken, position_ms: u64) -> BackendEvent {
        BackendEvent::Position {
            token,
            position_ms,
            duration_ms: None,
        }
    }

    #[test]
    fn load_replaces_then_preloads_paused_first() {
        let mut h = Harness::new();
        h.command(Command::Load {
            current: media(1),
            next: Some(media(2)),
            start_ms: 4_000,
            paused: true,
        });
        assert_eq!(
            h.port.calls,
            vec![
                Call::Paused(true),
                Call::Load {
                    token: 1,
                    mode: LoadMode::Replace,
                    start_ms: 4_000
                },
                Call::Load {
                    token: 2,
                    mode: LoadMode::Append,
                    start_ms: 0
                },
            ]
        );
    }

    #[test]
    fn positions_carry_the_current_token_once_it_started() {
        let mut h = Harness::new();
        h.command(Command::Load {
            current: media(7),
            next: None,
            start_ms: 0,
            paused: false,
        });
        // Left over from the file that was replaced.
        h.event(MpvEvent::TimePos(Some(80.0)));
        h.event(MpvEvent::StartFile { entry_id: 1 });
        h.event(MpvEvent::Duration(Some(3.0)));
        h.event(MpvEvent::TimePos(Some(0.5)));
        assert_eq!(
            h.take(),
            vec![BackendEvent::Position {
                token: 7,
                position_ms: 500,
                duration_ms: Some(3_000)
            }]
        );
    }

    #[test]
    fn positions_are_sent_at_most_four_times_a_second() {
        let mut h = Harness::new();
        h.playing_with_next();
        h.event(MpvEvent::TimePos(Some(1.0)));
        h.later(100);
        h.event(MpvEvent::TimePos(Some(1.1)));
        h.later(150);
        h.event(MpvEvent::TimePos(Some(1.25)));
        assert_eq!(h.take(), vec![position(1, 1_000), position(1, 1_250)]);
    }

    #[test]
    fn a_seek_sends_the_next_position_at_once() {
        let mut h = Harness::new();
        h.playing_with_next();
        h.event(MpvEvent::TimePos(Some(1.0)));
        h.command(Command::Seek(30_000));
        h.later(10);
        h.event(MpvEvent::TimePos(Some(30.0)));
        assert_eq!(h.port.calls, vec![Call::Seek(30_000)]);
        assert_eq!(h.take(), vec![position(1, 1_000), position(1, 30_000)]);
    }

    #[test]
    fn a_seek_before_the_file_loaded_runs_once_it_has() {
        let mut h = Harness::new();
        h.playing_with_next();
        h.port.seekable = false;
        h.command(Command::Seek(12_000));
        h.port.seekable = true;
        h.event(MpvEvent::FileLoaded);
        h.event(MpvEvent::FileLoaded);
        assert_eq!(h.port.calls, vec![Call::Seek(12_000), Call::Seek(12_000)]);
    }

    #[test]
    fn advancing_reports_the_preload_before_its_positions_and_drops_the_played_entry() {
        let mut h = Harness::new();
        h.playing_with_next();
        h.event(MpvEvent::EndFile {
            entry_id: 1,
            reason: EndReason::Eof,
        });
        h.port.activate(2);
        h.event(MpvEvent::StartFile { entry_id: 2 });
        h.later(1);
        h.event(MpvEvent::TimePos(Some(0.0)));
        assert_eq!(
            h.take(),
            vec![BackendEvent::AdvancedToNext { token: 2 }, position(2, 0)]
        );
        assert_eq!(h.port.calls, vec![Call::Remove(1)]);
        assert_eq!(h.port.ids(), vec![2]);
    }

    #[test]
    fn end_of_file_without_a_preload_is_ended() {
        let mut h = Harness::new();
        h.command(Command::Load {
            current: media(1),
            next: None,
            start_ms: 0,
            paused: false,
        });
        h.event(MpvEvent::StartFile { entry_id: 1 });
        h.event(MpvEvent::Duration(Some(200.0)));
        h.event(MpvEvent::TimePos(Some(199.9)));
        h.take();
        h.event(MpvEvent::EndFile {
            entry_id: 1,
            reason: EndReason::Eof,
        });
        h.later(500);
        h.event(MpvEvent::TimePos(Some(0.0)));
        assert_eq!(
            h.take(),
            vec![BackendEvent::Ended {
                token: 1,
                position_ms: 200_000
            }]
        );
        h.port.calls.clear();
        h.command(Command::SetNext(Some(media(2))));
        assert_eq!(h.port.calls, vec![]);
    }

    #[test]
    fn end_of_file_with_a_preload_waits_for_the_advance() {
        let mut h = Harness::new();
        h.playing_with_next();
        h.event(MpvEvent::EndFile {
            entry_id: 1,
            reason: EndReason::Eof,
        });
        assert_eq!(h.take(), vec![]);
    }

    #[test]
    fn errors_fail_the_entry_they_are_about() {
        let mut h = Harness::new();
        h.playing_with_next();
        h.event(MpvEvent::EndFile {
            entry_id: 2,
            reason: EndReason::Error("bad".into()),
        });
        h.event(MpvEvent::EndFile {
            entry_id: 1,
            reason: EndReason::Error("worse".into()),
        });
        h.event(MpvEvent::EndFile {
            entry_id: 99,
            reason: EndReason::Error("unknown".into()),
        });
        assert_eq!(
            h.take(),
            vec![
                BackendEvent::Failed {
                    token: 2,
                    reason: "bad".into()
                },
                BackendEvent::Failed {
                    token: 1,
                    reason: "worse".into()
                },
            ]
        );
    }

    #[test]
    fn stopped_and_replaced_entries_send_nothing() {
        let mut h = Harness::new();
        h.playing_with_next();
        h.command(Command::Load {
            current: media(3),
            next: None,
            start_ms: 0,
            paused: false,
        });
        h.event(MpvEvent::EndFile {
            entry_id: 1,
            reason: EndReason::Other,
        });
        h.event(MpvEvent::StartFile { entry_id: 2 });
        assert_eq!(h.take(), vec![]);
    }

    #[test]
    fn a_load_that_mpv_refuses_fails_its_token() {
        let mut h = Harness::new();
        h.command(Command::Load {
            current: Media {
                target: b"broken".to_vec(),
                ..media(5)
            },
            next: Some(media(6)),
            start_ms: 0,
            paused: false,
        });
        assert_eq!(
            h.take(),
            vec![BackendEvent::Failed {
                token: 5,
                reason: "broken".into()
            }]
        );
        assert_eq!(h.port.calls.last(), Some(&Call::Stop));
    }

    #[test]
    fn set_next_replaces_the_preload() {
        let mut h = Harness::new();
        h.playing_with_next();
        h.command(Command::SetNext(Some(media(3))));
        assert_eq!(
            h.port.calls,
            vec![
                Call::Clear,
                Call::Load {
                    token: 3,
                    mode: LoadMode::AppendPlay,
                    start_ms: 0
                }
            ]
        );
        assert_eq!(h.port.ids(), vec![1, 3]);
        h.port.activate(3);
        h.event(MpvEvent::StartFile { entry_id: 3 });
        assert_eq!(h.take(), vec![BackendEvent::AdvancedToNext { token: 3 }]);
    }

    #[test]
    fn set_next_none_clears_the_preload() {
        let mut h = Harness::new();
        h.playing_with_next();
        h.command(Command::SetNext(None));
        assert_eq!(h.port.ids(), vec![1]);
        h.event(MpvEvent::EndFile {
            entry_id: 1,
            reason: EndReason::Eof,
        });
        assert_eq!(
            h.take(),
            vec![BackendEvent::Ended {
                token: 1,
                position_ms: 0
            }]
        );
    }

    #[test]
    fn set_next_after_mpv_advanced_appends_after_the_new_current_entry() {
        let mut h = Harness::new();
        h.playing_with_next();
        // mpv moved to entry 2, but its start-file event is not handled yet.
        h.port.activate(2);
        h.command(Command::SetNext(Some(media(3))));
        assert_eq!(h.port.ids(), vec![2, 3]);
        h.event(MpvEvent::EndFile {
            entry_id: 1,
            reason: EndReason::Eof,
        });
        h.event(MpvEvent::StartFile { entry_id: 2 });
        assert_eq!(h.take(), vec![BackendEvent::AdvancedToNext { token: 2 }]);
        assert_eq!(h.port.ids(), vec![2, 3]);
        h.event(MpvEvent::EndFile {
            entry_id: 2,
            reason: EndReason::Eof,
        });
        h.port.activate(3);
        h.event(MpvEvent::StartFile { entry_id: 3 });
        assert_eq!(h.take(), vec![BackendEvent::AdvancedToNext { token: 3 }]);
    }

    #[test]
    fn a_current_entry_that_fails_with_a_preload_moves_on_to_it() {
        let mut h = Harness::new();
        h.playing_with_next();
        h.event(MpvEvent::EndFile {
            entry_id: 1,
            reason: EndReason::Error("bad".into()),
        });
        h.port.activate(2);
        h.event(MpvEvent::StartFile { entry_id: 2 });
        assert_eq!(
            h.take(),
            vec![
                BackendEvent::Failed {
                    token: 1,
                    reason: "bad".into()
                },
                BackendEvent::AdvancedToNext { token: 2 },
            ]
        );
    }

    #[test]
    fn pause_changes_carry_no_token() {
        let mut h = Harness::new();
        h.event(MpvEvent::Pause(true));
        assert_eq!(h.take(), vec![BackendEvent::Paused(true)]);
    }

    #[test]
    fn stop_forgets_every_entry() {
        let mut h = Harness::new();
        h.playing_with_next();
        h.command(Command::Stop);
        h.event(MpvEvent::StartFile { entry_id: 2 });
        h.event(MpvEvent::EndFile {
            entry_id: 1,
            reason: EndReason::Eof,
        });
        assert_eq!(h.take(), vec![]);
    }

    #[test]
    fn stream_headers_become_one_secret_field_list() {
        let stream = Media::new((
            1,
            Location::Stream {
                url: "https://music.example/Audio/a/universal".into(),
                headers: vec![("X-Emby-Token".into(), "abc".into())],
            },
        ));
        assert_eq!(stream.target, b"https://music.example/Audio/a/universal");
        let fields = stream.header_fields.unwrap();
        assert_eq!(fields.expose(), "X-Emby-Token: abc");
        assert!(!format!("{fields:?}").contains("abc"));
        assert!(media(2).header_fields.is_none());
    }

    #[test]
    fn mpv_versions_parse() {
        assert_eq!(parse_version("mpv v0.42.0"), Some((0, 42)));
        assert_eq!(parse_version("mpv 0.37.0"), Some((0, 37)));
        assert_eq!(parse_version("mpv v0.38.0-551-gabcdef"), Some((0, 38)));
        assert_eq!(parse_version("mpv 0.34"), Some((0, 34)));
        assert_eq!(parse_version("something else"), None);
        assert!(parse_version("mpv 0.34.1").unwrap() < MIN_VERSION);
    }

    #[test]
    fn too_old_names_the_minimum() {
        let error = StartError::TooOld {
            found: "mpv 0.34.1".into(),
        };
        assert_eq!(
            error.to_string(),
            "mpv 0.35 or newer is needed (found mpv 0.34.1)."
        );
    }

    #[test]
    fn end_reasons_from_mpv() {
        assert_eq!(
            EndReason::from_raw(sys::mpv_end_file_reason_MPV_END_FILE_REASON_EOF, 0),
            EndReason::Eof
        );
        assert_eq!(
            EndReason::from_raw(sys::mpv_end_file_reason_MPV_END_FILE_REASON_STOP, 0),
            EndReason::Other
        );
        assert!(matches!(
            EndReason::from_raw(
                sys::mpv_end_file_reason_MPV_END_FILE_REASON_ERROR,
                sys::mpv_error_MPV_ERROR_LOADING_FAILED
            ),
            EndReason::Error(_)
        ));
    }

    /// Real libmpv, silent: no audio output, no video, short generated local files.
    mod live {
        use super::*;
        use std::path::Path;

        const SILENT: &[(&str, &str)] = &[("ao", "null")];
        const TIMEOUT: Duration = Duration::from_secs(15);

        fn write_wav(path: &Path, ms: u32) {
            let rate = 8_000u32;
            let samples = rate * ms / 1000;
            let data_len = samples * 2;
            let mut bytes = Vec::new();
            bytes.extend_from_slice(b"RIFF");
            bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
            bytes.extend_from_slice(b"WAVEfmt ");
            bytes.extend_from_slice(&16u32.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes());
            bytes.extend_from_slice(&rate.to_le_bytes());
            bytes.extend_from_slice(&(rate * 2).to_le_bytes());
            bytes.extend_from_slice(&2u16.to_le_bytes());
            bytes.extend_from_slice(&16u16.to_le_bytes());
            bytes.extend_from_slice(b"data");
            bytes.extend_from_slice(&data_len.to_le_bytes());
            bytes.resize(bytes.len() + data_len as usize, 0);
            std::fs::write(path, bytes).unwrap();
        }

        fn file(dir: &tempfile::TempDir, name: &str, ms: u32) -> Location {
            let path = dir.path().join(name);
            write_wav(&path, ms);
            Location::File(path)
        }

        /// Collects events until one matches `done`.
        async fn until(
            events: &mut UnboundedReceiver<BackendEvent>,
            done: impl Fn(&BackendEvent) -> bool,
        ) -> Vec<BackendEvent> {
            let mut seen = Vec::new();
            loop {
                let event = tokio::time::timeout(TIMEOUT, events.recv())
                    .await
                    .unwrap_or_else(|_| panic!("timed out; saw {seen:?}"))
                    .expect("backend closed");
                let finished = done(&event);
                seen.push(event);
                if finished {
                    return seen;
                }
            }
        }

        #[tokio::test]
        async fn plays_through_the_preload_gaplessly_then_ends() {
            let dir = tempfile::tempdir().unwrap();
            let (tx, mut events) = unbounded_channel();
            let mut backend = MpvBackend::with_options(tx, SILENT).unwrap();
            backend.load(
                (1, file(&dir, "a.wav", 400)),
                Some((2, file(&dir, "b.wav", 400))),
                0,
                false,
            );
            let seen = until(&mut events, |e| matches!(e, BackendEvent::Ended { .. })).await;
            let advanced = seen
                .iter()
                .position(|e| *e == BackendEvent::AdvancedToNext { token: 2 })
                .unwrap_or_else(|| panic!("no advance in {seen:?}"));
            for (i, event) in seen.iter().enumerate() {
                if let BackendEvent::Position { token, .. } = event {
                    assert_eq!(*token, if i < advanced { 1 } else { 2 }, "{seen:?}");
                }
            }
            assert!(matches!(
                seen.last(),
                Some(BackendEvent::Ended { token: 2, .. })
            ));
            assert!(
                !seen
                    .iter()
                    .any(|e| matches!(e, BackendEvent::Failed { .. }))
            );
        }

        #[tokio::test]
        async fn a_preload_set_later_is_played_next() {
            let dir = tempfile::tempdir().unwrap();
            let (tx, mut events) = unbounded_channel();
            let mut backend = MpvBackend::with_options(tx, SILENT).unwrap();
            backend.load((1, file(&dir, "a.wav", 600)), None, 0, false);
            backend.set_next(Some((2, file(&dir, "b.wav", 300))));
            backend.set_next(Some((3, file(&dir, "c.wav", 300))));
            let seen = until(&mut events, |e| matches!(e, BackendEvent::Ended { .. })).await;
            assert!(
                seen.contains(&BackendEvent::AdvancedToNext { token: 3 }),
                "{seen:?}"
            );
            assert!(
                !seen.contains(&BackendEvent::AdvancedToNext { token: 2 }),
                "{seen:?}"
            );
            assert!(matches!(
                seen.last(),
                Some(BackendEvent::Ended { token: 3, .. })
            ));
        }

        #[tokio::test]
        async fn set_next_around_a_track_change_keeps_playing_in_order() {
            let dir = tempfile::tempdir().unwrap();
            let (tx, mut events) = unbounded_channel();
            let mut backend = MpvBackend::with_options(tx, SILENT).unwrap();
            let short = file(&dir, "short.wav", 250);
            backend.load(
                (1, file(&dir, "a.wav", 500)),
                Some((2, short.clone())),
                0,
                false,
            );
            let mut seen = Vec::new();
            let mut next_token = 3;
            let mut near_change = false;
            loop {
                // While the first song is about to end, a new next is sent every 10 ms.
                match tokio::time::timeout(Duration::from_millis(10), events.recv()).await {
                    Ok(Some(event)) => {
                        if matches!(event, BackendEvent::Position { token: 1, position_ms, .. } if position_ms >= 350)
                        {
                            near_change = true;
                        }
                        let ended = matches!(event, BackendEvent::Ended { .. });
                        seen.push(event);
                        if ended {
                            break;
                        }
                    }
                    Ok(None) => panic!("backend closed"),
                    Err(_) => {}
                }
                if near_change && next_token < 40 {
                    backend.set_next(Some((next_token, short.clone())));
                    next_token += 1;
                }
                assert!(seen.len() < 10_000 && next_token < 1_000, "{seen:?}");
            }
            assert!(
                !seen
                    .iter()
                    .any(|e| matches!(e, BackendEvent::Failed { .. })),
                "{seen:?}"
            );
            let mut playing = 1;
            for event in &seen {
                match event {
                    BackendEvent::AdvancedToNext { token } => {
                        assert!(*token > playing, "{seen:?}");
                        playing = *token;
                    }
                    BackendEvent::Position { token, .. } | BackendEvent::Ended { token, .. } => {
                        assert_eq!(*token, playing, "{seen:?}")
                    }
                    _ => {}
                }
            }
            assert!(playing > 1, "{seen:?}");
        }

        #[tokio::test]
        async fn streams_send_the_header_fields() {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!(
                "http://{}/Audio/a/universal",
                listener.local_addr().unwrap()
            );
            let server = std::thread::spawn(move || {
                use std::io::{Read, Write};
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buf = [0; 1024];
                while !request.ends_with(b"\r\n\r\n") {
                    let n = stream.read(&mut buf).unwrap();
                    if n == 0 {
                        break;
                    }
                    request.extend_from_slice(&buf[..n]);
                }
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                String::from_utf8_lossy(&request).into_owned()
            });
            let (tx, mut events) = unbounded_channel();
            let mut backend = MpvBackend::with_options(tx, SILENT).unwrap();
            backend.load(
                (
                    1,
                    Location::Stream {
                        url,
                        headers: vec![("X-Emby-Token".into(), "abc123".into())],
                    },
                ),
                None,
                0,
                false,
            );
            let seen = until(&mut events, |e| matches!(e, BackendEvent::Failed { .. })).await;
            assert!(
                matches!(seen.last(), Some(BackendEvent::Failed { token: 1, reason }) if !reason.contains("abc123"))
            );
            let request = server.join().unwrap();
            assert!(request.contains("X-Emby-Token: abc123\r\n"), "{request}");
        }

        #[tokio::test]
        async fn a_missing_file_fails() {
            let dir = tempfile::tempdir().unwrap();
            let (tx, mut events) = unbounded_channel();
            let mut backend = MpvBackend::with_options(tx, SILENT).unwrap();
            backend.load(
                (1, Location::File(dir.path().join("missing.flac"))),
                None,
                0,
                false,
            );
            let seen = until(&mut events, |e| matches!(e, BackendEvent::Failed { .. })).await;
            assert!(matches!(
                seen.last(),
                Some(BackendEvent::Failed { token: 1, .. })
            ));
        }

        #[tokio::test]
        async fn starts_paused_at_the_given_position_and_seeks() {
            let dir = tempfile::tempdir().unwrap();
            let (tx, mut events) = unbounded_channel();
            let mut backend = MpvBackend::with_options(tx, SILENT).unwrap();
            backend.load((1, file(&dir, "a.wav", 3_000)), None, 1_000, true);
            let at_start = |e: &BackendEvent| matches!(e, BackendEvent::Position { token: 1, position_ms, .. } if *position_ms >= 900);
            let seen = until(&mut events, at_start).await;
            assert!(seen.contains(&BackendEvent::Paused(true)), "{seen:?}");
            backend.seek(2_500);
            until(&mut events, |e| {
                matches!(e, BackendEvent::Position { token: 1, position_ms, .. } if *position_ms >= 2_400)
            })
            .await;
            backend.set_paused(false);
            let seen = until(&mut events, |e| matches!(e, BackendEvent::Ended { .. })).await;
            assert!(seen.contains(&BackendEvent::Paused(false)), "{seen:?}");
            assert!(matches!(
                seen.last(),
                Some(BackendEvent::Ended { token: 1, .. })
            ));
        }
    }
}
