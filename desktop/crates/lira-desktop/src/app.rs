//! The application shell: picks the sign-in screen or the signed-in layout, and routes
//! messages to screens.
//!
//! **Screens.** A screen is a module in `screen/` with a state struct, its own `Message` enum
//! and these methods:
//! - `update(&mut self, message, &Services) -> Task<Message>`: the only place a screen touches
//!   services. It clones what it needs (`Arc`s, the `Store`, the client) into the returned task.
//! - `view(&self, …) -> Element<Message>`: renders screen state only; it gets plain data
//!   (such as the signed-in `Account`) as arguments, never services.
//! - `subscription(&self, &Services) -> Subscription<Message>` when it follows live state.
//!
//! The app wraps each screen's messages in a [`Message`] variant and maps tasks, elements and
//! subscriptions with that variant.
//!
//! **State from services.** Services publish state through `tokio::sync::watch` channels; use
//! [`watch`] to turn one into a subscription that emits the current value and then every
//! change. Screens that show database data subscribe to `store.changes(topic)` the same way
//! and re-run their queries on each value. App-wide switches (signed in or out) follow the
//! session's watch channel rather than screen return values, so a screen only has to call the
//! service.
//!
//! **Outcomes after a switch.** A screen task can finish after the app has left that screen
//! (signing out ends the shell before the sign-out task reports). The app matches such
//! messages before routing by state and shows failures in [`App`]'s notice, which stays on
//! top of every state until dismissed.
//!
//! **Content.** The shell shows a stack of [`Content`] entries: a section's list at the bottom
//! and pages opened from rows above it. Each entry has an id, and its messages travel as
//! `Message::Content(id, …)`, so a late answer reaches the entry it was asked by, or nothing
//! if that entry is gone. A row's request to open a page is intercepted here before routing.
//! Only the top entry subscribes; one that comes back to the top reloads itself and scrolls
//! back to where it was.
//!
//! **Playback.** Screens, the player bar, the queue panel and keys ask for changes to what
//! plays with a [`Playback`] value; screens put it in their own message, which the app
//! intercepts like a page request. The app alone sends them to the `PlaybackHandle`, and
//! follows its state through [`watch`].
//!
//! **Offline.** The app follows the services' [`Playability`] and hands it to every view that
//! shows songs, which grey out and disable the ones that can't play; while offline, a strip
//! above the player bar says so.
//!
//! [`Playability`]: lira_core::playability::Playability
//!
//! **Downloads.** The app also follows the downloaded songs and hands them, with the
//! playability, to song views as [`SongStates`], so every song row carries its download mark.
//! Album, playlist and Favourites pages own a download button; it and the Downloads screen
//! call the `Downloads` service themselves and reload on the `Downloads` topic.
//!
//! **Edits.** Favourite and playlist changes travel like playback requests: screens, the player
//! bar and the queue panel ask with an [`Edit`], which the app intercepts and makes through the
//! services. A Jellyfin song's heart changes only once the server and then the database have, so
//! a failure leaves it as it was and shows in the notice; a local song's changes on the device
//! alone. "Add to playlist" opens the playlist picker over the shell. Views offer no edits of
//! Jellyfin songs while offline.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::time::Duration;

use iced::futures::Stream;
use iced::widget::{
    Id, button, center, column, container, opaque, operation, progress_bar, row, rule, stack, text,
    text_input,
};
use iced::{Color, Element, Fill, Subscription, Task, Theme, keyboard, window};
use lira_core::favorites::FavoriteKind;
use lira_core::model::{Account, AccountId, TrackRef};
use lira_core::playback::PlaybackState;
use lira_core::sync::SyncStatus;
use tokio::sync::watch as tokio_watch;

use crate::content::{self, Content};
use crate::library::RELOAD_INTERVAL;
use crate::message::{Edit, Message, Playback};
use crate::navigation::{Navigation, Page};
use crate::player_bar::{self, PlayerBar};
use crate::playlist_picker::{self, PlaylistPicker};
use crate::queue_panel::{self, QueuePanel};
use crate::screen::{account, search, signin};
use crate::services::Services;
use crate::syncing;
use crate::widget::track_row::SongStates;

const SEARCH_ID: &str = "search";
/// Set while the user chose to use Lira with local files only, so the shell opens without an
/// account at start.
const LOCAL_ONLY_KEY: &str = "local_only";
/// The longest quitting waits for playback to shut down (saving the position, sending the last
/// play reports and closing mpv).
const QUIT_WAIT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Home,
    Albums,
    Artists,
    Songs,
    Playlists,
    Favourites,
    Local,
    Downloads,
    Account,
}

impl Section {
    const ALL: [Section; 9] = [
        Section::Home,
        Section::Albums,
        Section::Artists,
        Section::Songs,
        Section::Playlists,
        Section::Favourites,
        Section::Local,
        Section::Downloads,
        Section::Account,
    ];

    /// Whether the section shows with no Jellyfin account.
    fn is_local(self) -> bool {
        matches!(
            self,
            Section::Playlists | Section::Favourites | Section::Local | Section::Account
        )
    }

    fn label(self) -> &'static str {
        match self {
            Section::Home => "Home",
            Section::Albums => "Albums",
            Section::Artists => "Artists",
            Section::Songs => "Songs",
            Section::Playlists => "Playlists",
            Section::Favourites => "Favourites",
            Section::Local => "Local files",
            Section::Downloads => "Downloads",
            Section::Account => "Account",
        }
    }
}

pub struct App {
    services: Services,
    theme: Theme,
    state: State,
    notice: Option<String>,
    sync: SyncStatus,
    sync_error: Option<String>,
    playback: PlaybackState,
    /// Whether each song can play and where its download stands.
    states: SongStates,
    player: PlayerBar,
    queue_panel: QueuePanel,
    queue_open: bool,
    quitting: bool,
    /// Shown over the shell while songs are being added to a playlist.
    picker: Option<PlaylistPicker>,
    /// Favourite marks of songs changed since sign-in: the queue keeps the songs as they were
    /// when queued, and the player bar shows these instead.
    track_favorites: HashMap<TrackRef, bool>,
}

enum State {
    /// Restoring the saved session.
    Starting,
    SignedOut(signin::SignIn),
    Shell(Shell),
}

/// The main layout: sidebar, search field and content.
struct Shell {
    /// `None` when using local files only.
    jellyfin: Option<Account>,
    local_account: AccountId,
    section: Section,
    search: String,
    nav: Navigation<Entry>,
    next_id: u64,
    account_screen: account::AccountScreen,
}

struct Entry {
    id: u64,
    /// The account the entry shows; pages opened from it show the same one.
    account: AccountId,
    content: Content,
}

impl Shell {
    fn new(jellyfin: Option<Account>, services: &Services) -> Self {
        let section = if jellyfin.is_some() {
            Section::Home
        } else {
            Section::Local
        };
        let account = jellyfin.as_ref().map_or(services.local_account, |a| a.id);
        let root = Entry {
            id: 0,
            account,
            content: Content::section(section, account, services.local_account, 0),
        };
        Self {
            jellyfin,
            local_account: services.local_account,
            section,
            search: String::new(),
            nav: Navigation::new(root),
            next_id: 1,
            account_screen: account::AccountScreen::new(services),
        }
    }

    /// The account the section's entries show: the local one in Local files, else the
    /// Jellyfin one, else the local one.
    fn section_account(&self, section: Section) -> AccountId {
        match (&self.jellyfin, section) {
            (Some(account), section) if section != Section::Local => account.id,
            _ => self.local_account,
        }
    }

    fn sections(&self) -> impl Iterator<Item = Section> + use<> {
        let jellyfin = self.jellyfin.is_some();
        Section::ALL
            .into_iter()
            .filter(move |section| jellyfin || section.is_local())
    }

    /// A new entry for `account`; `make` gets whether it is the local account, and the key.
    fn entry(&mut self, account: AccountId, make: impl FnOnce(bool, u64) -> Content) -> Entry {
        let id = self.next_id;
        self.next_id += 1;
        Entry {
            id,
            account,
            content: make(account == self.local_account, id),
        }
    }

    fn select(&mut self, section: Section) {
        self.section = section;
        self.search.clear();
        let (account, local) = (self.section_account(section), self.local_account);
        let root = self.entry(account, |_, key| {
            Content::section(section, account, local, key)
        });
        self.nav.reset(root);
    }

    fn open(&mut self, page: Page, account: AccountId) {
        let entry = self.entry(account, |local, key| {
            Content::page(page, account, local, key)
        });
        self.nav.push(entry);
    }

    /// The search field changed: shows the search results, or leaves them and every page
    /// opened from them when it is cleared.
    fn search_input(&mut self, input: String) -> Option<(u64, content::Message)> {
        self.search = input.clone();
        let searching = self.nav.any(|entry| entry.content.is_search());
        if input.trim().is_empty() {
            self.nav.back_past(|entry| entry.content.is_search());
        } else if searching {
            while !self.nav.current().content.is_search() && self.nav.back() {}
        } else {
            let account = self.section_account(self.section);
            let entry = self.entry(account, |local, key| {
                let search = search::Search::new(input.clone(), account, key);
                Content::Search(if local { search.local_covers() } else { search })
            });
            self.nav.push(entry);
        }
        let id = self.nav.get_mut(|entry| entry.content.is_search())?.id;
        Some((
            id,
            content::Message::Search(search::Message::QueryChanged(input)),
        ))
    }
}

impl App {
    pub fn new(services: Services, dark: bool) -> (Self, Task<Message>) {
        let (session, store) = (services.session.clone(), services.store.clone());
        let restore = Task::future(async move {
            let account = session.restore().await.map_err(|e| e.to_string());
            let local_only = match store.get_setting(LOCAL_ONLY_KEY).await {
                Ok(value) => value.is_some(),
                Err(error) => {
                    tracing::warn!("couldn't read the {LOCAL_ONLY_KEY} setting: {error}");
                    false
                }
            };
            Message::Restored {
                account,
                local_only,
            }
        });
        let app = Self {
            theme: crate::theme::theme(dark),
            state: State::Starting,
            notice: services.playback_error.clone(),
            sync: SyncStatus::Idle,
            sync_error: None,
            playback: PlaybackState::default(),
            states: SongStates::default(),
            player: PlayerBar::new(services.local_account),
            queue_panel: QueuePanel::default(),
            queue_open: false,
            quitting: false,
            picker: None,
            track_favorites: HashMap::new(),
            services,
        };
        (app, restore)
    }

    pub fn theme(&self) -> Theme {
        self.theme.clone()
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Restored {
                account,
                local_only,
            } => {
                let account = account.unwrap_or_else(|error| {
                    tracing::error!("couldn't restore the session: {error}");
                    None
                });
                if account.is_none() && local_only {
                    self.open_local_only();
                    return Task::none();
                }
                self.show(account)
            }
            Message::LocalOnlySaved(result) => {
                if let Err(error) = result {
                    tracing::warn!("couldn't save the local-only choice: {error}");
                }
                Task::none()
            }
            Message::SignIn(signin::Message::UseLocalFiles) => {
                if !matches!(self.state, State::SignedOut(_)) {
                    return Task::none();
                }
                self.open_local_only();
                let store = self.services.store.clone();
                Task::future(async move {
                    let saved = store.set_setting(LOCAL_ONLY_KEY, "1").await;
                    Message::LocalOnlySaved(saved.map_err(|e| e.to_string()))
                })
            }
            Message::Account(account::Message::SignIn) => {
                if matches!(&self.state, State::Shell(shell) if shell.jellyfin.is_none()) {
                    self.state = State::SignedOut(signin::SignIn::new());
                    self.picker = None;
                }
                Task::none()
            }
            Message::AccountChanged(account) => {
                if matches!(self.state, State::Starting) {
                    Task::none()
                } else {
                    self.show(account)
                }
            }
            Message::Navigate(section) => {
                if let State::Shell(shell) = &mut self.state {
                    shell.select(section);
                }
                Task::none()
            }
            Message::Back => {
                let State::Shell(shell) = &mut self.state else {
                    return Task::none();
                };
                shell.nav.back();
                if !shell.nav.any(|entry| entry.content.is_search()) {
                    shell.search.clear();
                }
                shell.nav.current().content.restore_scroll()
            }
            Message::SearchInput(input) => {
                let State::Shell(shell) = &mut self.state else {
                    return Task::none();
                };
                let before = shell.nav.current().id;
                let routed = shell.search_input(input);
                let restore = if shell.nav.current().id == before {
                    Task::none()
                } else {
                    shell.nav.current().content.restore_scroll()
                };
                let routed = match routed {
                    Some((id, message)) => self.route(id, message),
                    None => Task::none(),
                };
                Task::batch([restore, routed])
            }
            Message::FocusSearch => match self.state {
                State::Shell(_) => operation::focus(Id::new(SEARCH_ID)),
                _ => Task::none(),
            },
            Message::SyncNow => request_sync(&self.services),
            Message::SyncStatus(status) => {
                self.sync_error = syncing::failure(&status);
                self.sync = status;
                Task::none()
            }
            Message::DismissSyncError => {
                self.sync_error = None;
                Task::none()
            }
            Message::Content(id, message) => {
                let State::Shell(shell) = &mut self.state else {
                    return Task::none();
                };
                if let Some(page) = message.opened() {
                    if let Some(entry) = shell.nav.get_mut(|entry| entry.id == id) {
                        let (page, account) = page.clone().resolve(entry.account);
                        shell.open(page, account);
                    }
                    return Task::none();
                }
                if let Some(playback) = message.playback() {
                    self.play(playback.clone());
                    return Task::none();
                }
                if let Some(edit) = message.edit() {
                    let edit = edit.clone();
                    return self.edit(edit);
                }
                if message.closes() {
                    shell.nav.back_past(|entry| entry.id == id);
                    return shell.nav.current().content.restore_scroll();
                }
                self.route(id, message)
            }
            Message::Quit => {
                if std::mem::replace(&mut self.quitting, true) {
                    return Task::none();
                }
                match self.services.playback.clone() {
                    Some(handle) => Task::perform(
                        async move {
                            if tokio::time::timeout(QUIT_WAIT, handle.shutdown())
                                .await
                                .is_err()
                            {
                                tracing::warn!("playback didn't shut down in time");
                            }
                        },
                        |()| Message::Exit,
                    ),
                    None => iced::exit(),
                }
            }
            Message::Exit => iced::exit(),
            Message::Playback(playback) => {
                self.play(playback);
                Task::none()
            }
            Message::PlaybackChanged(state) => {
                self.playback = state;
                self.player
                    .changed(&self.playback, &self.services.covers)
                    .map(Message::Player)
            }
            Message::PlayabilityChanged(playability) => {
                self.states.playability = playability;
                Task::none()
            }
            Message::DownloadsChanged(songs) => {
                self.states.downloads = songs;
                Task::none()
            }
            Message::Player(player_bar::Message::OpenAlbum(id)) => {
                if let (State::Shell(shell), Some(entry)) =
                    (&mut self.state, self.playback.current())
                {
                    shell.open(Page::Album(id), entry.item.account);
                }
                Task::none()
            }
            Message::Player(player_bar::Message::Edit(edit)) => self.edit(edit),
            Message::Player(player_bar::Message::ToggleQueue) => {
                self.queue_open = !self.queue_open;
                Task::none()
            }
            Message::Player(message) => {
                if let Some(playback) = self.player.update(message) {
                    self.play(playback);
                }
                Task::none()
            }
            Message::Queue(queue_panel::Message::SaveAsPlaylist) => {
                let tracks = queue_panel::shown_track_refs(&self.playback.queue);
                self.edit(Edit::AddToPlaylist(tracks))
            }
            Message::Queue(message) => {
                let from_key = matches!(
                    message,
                    queue_panel::Message::RemoveSelected
                        | queue_panel::Message::MoveSelectedUp
                        | queue_panel::Message::MoveSelectedDown
                );
                if from_key && !self.queue_open {
                    return Task::none();
                }
                if let Some(playback) = self.queue_panel.update(message, &self.playback.queue) {
                    self.play(playback);
                }
                Task::none()
            }
            Message::FavoriteSet {
                account,
                kind,
                id,
                on,
                result,
            } => {
                match result {
                    Ok(()) if kind == FavoriteKind::Track => {
                        self.track_favorites.insert(TrackRef { account, id }, on);
                    }
                    Ok(()) => {}
                    Err(error) => {
                        self.notice = Some(format!("Couldn't change the favourite: {error}"));
                    }
                }
                Task::none()
            }
            Message::Picker(message) => self.picker_message(message),
            Message::DismissNotice => {
                self.notice = None;
                Task::none()
            }
            Message::Account(account::Message::SignedOut(result)) => {
                if let Err(error) = result {
                    tracing::error!("couldn't remove the account's local data: {error}");
                    self.notice = Some(format!(
                        "Signed out, but some of this account's data couldn't be removed: {error}"
                    ));
                }
                Task::none()
            }
            Message::SignIn(message) => match &mut self.state {
                State::SignedOut(screen) => {
                    screen.update(message, &self.services).map(Message::SignIn)
                }
                _ => Task::none(),
            },
            Message::Account(message) => match &mut self.state {
                State::Shell(shell) => shell
                    .account_screen
                    .update(message, &self.services)
                    .map(Message::Account),
                _ => Task::none(),
            },
        }
    }

    /// Makes a change to the library: a local song's on the device, a Jellyfin song's on the
    /// server, which needs it signed in and online.
    fn edit(&mut self, edit: Edit) -> Task<Message> {
        let State::Shell(shell) = &self.state else {
            return Task::none();
        };
        let signed_in = shell.jellyfin.as_ref().map(|account| account.id);
        let local = self.services.local_account;
        match edit {
            Edit::Favorite {
                account,
                kind,
                id,
                on,
            } => {
                let known = account == local || Some(account) == signed_in;
                if !known || !self.states.can_edit(account) {
                    return Task::none();
                }
                let favorites = self.services.favorites.clone();
                Task::future(async move {
                    let result = favorites
                        .set(account, kind, &id, on)
                        .await
                        .map_err(|error| error.to_string());
                    Message::FavoriteSet {
                        account,
                        kind,
                        id,
                        on,
                        result,
                    }
                })
            }
            Edit::AddToPlaylist(tracks) => {
                if tracks.is_empty() || self.picker.is_some() {
                    return Task::none();
                }
                let (picker, load) =
                    PlaylistPicker::open(signed_in, local, tracks, &self.services.store);
                self.picker = Some(picker);
                Task::batch([
                    load.map(Message::Picker),
                    operation::focus(Id::new(playlist_picker::NAME_ID)),
                ])
            }
        }
    }

    /// Closes the picker once its change is made; a change that finishes after the picker
    /// closed (on signing out) reports a failure in the notice.
    fn picker_message(&mut self, message: playlist_picker::Message) -> Task<Message> {
        use playlist_picker::Message as Picker;
        let Some(picker) = &mut self.picker else {
            if let Picker::Done(Err(error)) = message {
                self.notice = Some(format!("Couldn't change the playlist: {error}"));
            }
            return Task::none();
        };
        let close = match &message {
            Picker::Done(Ok(_)) => true,
            Picker::Cancel => !picker.is_working(),
            _ => false,
        };
        if close {
            self.picker = None;
            return Task::none();
        }
        picker.update(message, &self.services).map(Message::Picker)
    }

    /// Whether the song playing now can be favourited: a local song always, a song of the
    /// signed-in Jellyfin account while online.
    fn current_editable(&self) -> bool {
        let signed_in = match &self.state {
            State::Shell(shell) => shell.jellyfin.as_ref().map(|account| account.id),
            _ => None,
        };
        self.playback.current().is_some_and(|entry| {
            let account = entry.item.account;
            self.states.can_edit(account)
                && (self.states.is_local(account) || Some(account) == signed_in)
        })
    }

    /// Whether the song playing now is a favourite, counting changes made since it was queued.
    fn current_favorite(&self) -> bool {
        self.playback.current().is_some_and(|entry| {
            let key = TrackRef {
                account: entry.item.account,
                id: entry.item.track.id.clone(),
            };
            self.track_favorites
                .get(&key)
                .copied()
                .unwrap_or(entry.item.track.is_favorite)
        })
    }

    fn play(&self, playback: Playback) {
        if let Some(handle) = &self.services.playback {
            playback.send(handle);
        }
    }

    /// Sends `message` to the entry `id` if the shell still has it.
    fn route(&mut self, id: u64, message: content::Message) -> Task<Message> {
        let State::Shell(shell) = &mut self.state else {
            return Task::none();
        };
        match shell.nav.get_mut(|entry| entry.id == id) {
            Some(entry) => entry
                .content
                .update(message, &self.services)
                .map(move |message| Message::Content(id, message)),
            None => Task::none(),
        }
    }

    /// Opens the shell with no Jellyfin account.
    fn open_local_only(&mut self) {
        self.state = State::Shell(Shell::new(None, &self.services));
        self.picker = None;
        self.track_favorites.clear();
    }

    /// Switches between the sign-in screen and the shell, keeping the shell when only the
    /// account's details changed. A new shell starts syncing its account; signing in ends
    /// local-only use, and signing out leaves the shell even then.
    fn show(&mut self, account: Option<Account>) -> Task<Message> {
        match (account, &mut self.state) {
            (Some(account), State::Shell(shell))
                if shell.jellyfin.as_ref().is_some_and(|a| a.id == account.id) =>
            {
                shell.jellyfin = Some(account);
                Task::none()
            }
            (Some(account), _) => {
                self.state = State::Shell(Shell::new(Some(account.clone()), &self.services));
                self.picker = None;
                self.track_favorites.clear();
                let services = self.services.clone();
                Task::future(async move {
                    services.start_sync(&account);
                    let cleared = services.store.delete_setting(LOCAL_ONLY_KEY).await;
                    Message::LocalOnlySaved(cleared.map_err(|e| e.to_string()))
                })
            }
            (None, State::SignedOut(_)) => Task::none(),
            (None, State::Shell(shell)) if shell.jellyfin.is_none() => Task::none(),
            (None, _) => {
                self.state = State::SignedOut(signin::SignIn::new());
                self.picker = None;
                self.track_favorites.clear();
                self.sync = SyncStatus::Idle;
                self.sync_error = None;
                Task::none()
            }
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let online = !self.states.is_offline();
        let content: Element<'_, Message> = match &self.state {
            State::Starting => center(text("Lira").size(28)).into(),
            State::SignedOut(screen) => screen.view().map(Message::SignIn),
            State::Shell(shell) => {
                let mut middle = row![shell_view(shell, &self.sync, &self.states)];
                if self.queue_open {
                    middle = middle
                        .push(rule::vertical(1))
                        .push(self.queue_panel.view(&self.playback).map(Message::Queue));
                }
                let mut layout = column![container(middle).height(Fill)];
                if self.states.is_offline() {
                    layout = layout.push(player_bar::offline_strip());
                }
                layout
                    .push(
                        self.player
                            .view(
                                &self.playback,
                                self.queue_open,
                                self.current_favorite(),
                                self.current_editable(),
                            )
                            .map(Message::Player),
                    )
                    .into()
            }
        };
        let content = match (&self.picker, &self.state) {
            (Some(picker), State::Shell(_)) => stack![
                content,
                opaque(center(picker.view(online).map(Message::Picker)).style(backdrop)),
            ]
            .into(),
            _ => content,
        };
        let mut banners = column![];
        if let Some(notice) = &self.notice {
            banners = banners.push(banner(notice, "Dismiss", Message::DismissNotice));
        }
        if let (Some(error), State::Shell(_)) = (&self.sync_error, &self.state) {
            banners = banners.push(banner(error, "Dismiss", Message::DismissSyncError));
        }
        column![banners, content].into()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let keys = keyboard::listen().filter_map(|event| {
            let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
                return None;
            };
            use keyboard::key::Named;
            match key.as_ref() {
                keyboard::Key::Character("q") if modifiers.command() => Some(Message::Quit),
                keyboard::Key::Character("f") if modifiers.command() => Some(Message::FocusSearch),
                keyboard::Key::Named(Named::F5) => Some(Message::SyncNow),
                keyboard::Key::Named(Named::Space) if modifiers.is_empty() => {
                    Some(Message::Playback(Playback::TogglePlayPause))
                }
                keyboard::Key::Named(Named::ArrowRight) if modifiers.command() => {
                    Some(Message::Playback(Playback::Next))
                }
                keyboard::Key::Named(Named::ArrowLeft) if modifiers.command() => {
                    Some(Message::Playback(Playback::Previous))
                }
                keyboard::Key::Named(Named::Delete) if modifiers.is_empty() => {
                    Some(Message::Queue(queue_panel::Message::RemoveSelected))
                }
                keyboard::Key::Named(Named::ArrowUp) if modifiers.alt() => {
                    Some(Message::Queue(queue_panel::Message::MoveSelectedUp))
                }
                keyboard::Key::Named(Named::ArrowDown) if modifiers.alt() => {
                    Some(Message::Queue(queue_panel::Message::MoveSelectedDown))
                }
                _ => None,
            }
        });
        let close = window::close_requests().map(|_| Message::Quit);
        let playability = watch("playability", self.services.playability.clone())
            .map(Message::PlayabilityChanged);
        let downloads = throttled_watch(
            "downloaded-songs",
            self.services.downloads.songs(),
            RELOAD_INTERVAL,
        )
        .map(Message::DownloadsChanged);
        let playback = match &self.services.playback {
            Some(handle) => watch("playback", handle.state()).map(Message::PlaybackChanged),
            None => Subscription::none(),
        };
        // Not before the restore finishes, so the initial "nobody" cannot flash the sign-in.
        let account = match self.state {
            State::Starting => Subscription::none(),
            _ => watch("account", self.services.session.account()).map(Message::AccountChanged),
        };
        let shell = match &self.state {
            State::Shell(shell) => Subscription::batch([
                watch("sync", self.services.sync.status()).map(Message::SyncStatus),
                shell
                    .account_screen
                    .subscription(&self.services)
                    .map(Message::Account),
                {
                    let entry = shell.nav.current();
                    let id = entry.id;
                    entry
                        .content
                        .subscription(&self.services)
                        .with(id)
                        .map(|(id, message)| Message::Content(id, message))
                },
            ]),
            _ => Subscription::none(),
        };
        Subscription::batch([
            keys,
            close,
            playback,
            playability,
            downloads,
            account,
            shell,
        ])
    }
}

fn request_sync(services: &Services) -> Task<Message> {
    let services = services.clone();
    Task::future(async move { services.request_sync() }).discard()
}

fn backdrop(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(
            Color {
                a: 0.5,
                ..Color::BLACK
            }
            .into(),
        ),
        ..container::Style::default()
    }
}

fn banner<'a>(message: &'a str, action: &'a str, on_press: Message) -> Element<'a, Message> {
    container(
        row![
            text(message).style(text::danger).width(Fill),
            button(text(action)).on_press(on_press).style(button::text),
        ]
        .spacing(8)
        .padding(8),
    )
    .style(container::bordered_box)
    .into()
}

fn shell_view<'a>(
    shell: &'a Shell,
    sync: &SyncStatus,
    states: &'a SongStates,
) -> Element<'a, Message> {
    let entries = shell.sections().map(|section| {
        let style = if section == shell.section {
            button::primary
        } else {
            button::text
        };
        button(text(section.label()))
            .width(Fill)
            .style(style)
            .on_press(Message::Navigate(section))
            .into()
    });
    let sidebar = container(
        column![text("Lira").size(22), column(entries).spacing(2)]
            .spacing(16)
            .padding(12),
    )
    .width(180)
    .height(Fill);

    let entry = shell.nav.current();
    let content: Element<'a, Message> = match &entry.content {
        Content::Account => shell
            .account_screen
            .view(shell.jellyfin.as_ref())
            .map(Message::Account),
        content => {
            let id = entry.id;
            content
                .view(states)
                .map(move |message| Message::Content(id, message))
        }
    };

    let mut top = row![].spacing(8).padding(8);
    if shell.nav.can_go_back() {
        top = top.push(
            button(text("Back"))
                .on_press(Message::Back)
                .style(button::secondary),
        );
    }
    top = top.push(
        text_input("Search", &shell.search)
            .id(Id::new(SEARCH_ID))
            .on_input(Message::SearchInput)
            .padding(8),
    );

    let mut main = column![top];
    if let Some(progress) = syncing::first_sync(sync) {
        main = main.push(
            column![
                text(progress.label).size(13),
                progress_bar(0.0..=1.0, progress.fraction.unwrap_or(0.0)).girth(6),
            ]
            .spacing(4)
            .padding([0, 12]),
        );
    }
    main = main.push(container(content).width(Fill).height(Fill));

    row![sidebar, rule::vertical(1), main.width(Fill)].into()
}

/// A subscription that emits `rx`'s current value, then every new one. `id` names the
/// subscription: two calls with the same id are one subscription, so include anything that
/// changes which channel is watched (such as an account id) in it.
pub fn watch<I, T>(id: I, rx: tokio_watch::Receiver<T>) -> Subscription<T>
where
    I: Hash + 'static,
    T: Clone + Send + Sync + 'static,
{
    struct Watched<I, T> {
        id: I,
        rx: tokio_watch::Receiver<T>,
    }

    impl<I: Hash, T> Hash for Watched<I, T> {
        fn hash<H: Hasher>(&self, state: &mut H) {
            self.id.hash(state);
        }
    }

    Subscription::run_with(Watched { id, rx }, |watched| {
        futures::stream::unfold((watched.rx.clone(), true), |(mut rx, first)| async move {
            if !first {
                rx.changed().await.ok()?;
            }
            let value = rx.borrow_and_update().clone();
            Some((value, (rx, false)))
        })
    })
}

/// Like [`watch`], but after the current value it emits at most once per `interval`. A change
/// inside an interval is emitted when the interval ends, so the latest value always arrives.
pub fn throttled_watch<I, T>(
    id: I,
    rx: tokio_watch::Receiver<T>,
    interval: Duration,
) -> Subscription<T>
where
    I: Hash + 'static,
    T: Clone + Send + Sync + 'static,
{
    struct Watched<I, T> {
        id: I,
        rx: tokio_watch::Receiver<T>,
        interval: Duration,
    }

    impl<I: Hash, T> Hash for Watched<I, T> {
        fn hash<H: Hasher>(&self, state: &mut H) {
            self.id.hash(state);
        }
    }

    Subscription::run_with(Watched { id, rx, interval }, |watched| {
        throttle(watched.rx.clone(), watched.interval)
    })
}

fn throttle<T: Clone>(rx: tokio_watch::Receiver<T>, interval: Duration) -> impl Stream<Item = T> {
    use tokio::time::{Instant, sleep_until};
    futures::stream::unfold((rx, None::<Instant>), move |(mut rx, last)| async move {
        if let Some(last) = last {
            rx.changed().await.ok()?;
            sleep_until(last + interval).await;
        }
        let value = rx.borrow_and_update().clone();
        Some((value, (rx, Some(Instant::now()))))
    })
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use futures::StreamExt;

    use super::*;

    #[tokio::test]
    async fn throttled_changes_arrive_once_per_interval_with_the_latest_value() {
        const INTERVAL: Duration = Duration::from_millis(300);
        let (tx, rx) = tokio_watch::channel(0);
        let mut changes = std::pin::pin!(throttle(rx, INTERVAL));

        let start = Instant::now();
        assert_eq!(changes.next().await, Some(0));
        tx.send_replace(1);
        tx.send_replace(2);
        assert_eq!(changes.next().await, Some(2));
        assert!(start.elapsed() >= INTERVAL);

        tokio::time::sleep(INTERVAL).await;
        let idle = Instant::now();
        tx.send_replace(3);
        assert_eq!(changes.next().await, Some(3));
        assert!(idle.elapsed() < INTERVAL);
    }
}
