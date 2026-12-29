//! The Downloads section: space used and free, songs downloading now, failures, downloaded
//! collections and the download settings. Also the download button that album, playlist and
//! Favourites pages show.

use std::collections::HashMap;
use std::hash::Hash;
use std::time::Duration;

use iced::widget::{Space, button, column, container, progress_bar, row, scrollable, text};
use iced::{Alignment, Element, Fill, Subscription, Task};
use lira_core::downloads::engine::ActiveDownload;
use lira_core::downloads::quality::DownloadQuality;
use lira_core::downloads::{
    CollectionKind, CollectionStatus, DownloadCollection, DownloadSummary, Downloads,
    FailedDownload,
};
use lira_core::model::AccountId;
use lira_core::store::{Store, StoreError, Topic};

use crate::app::throttled_watch;
use crate::library::{RELOAD_INTERVAL, library_changes, muted};
use crate::navigation::Page;
use crate::services::Services;

/// The shortest time between two progress updates of the songs downloading now.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

/// Emits once at start, then after download changes at most once per [`RELOAD_INTERVAL`].
/// `id` names the subscription, as for [`crate::app::watch`].
pub fn download_changes<I: Hash + 'static>(id: I, store: &Store) -> Subscription<()> {
    throttled_watch(id, store.changes(Topic::Downloads), RELOAD_INTERVAL).map(|_| ())
}

/// What the screen reads from the database on every change.
#[derive(Debug, Clone)]
pub struct Overview {
    summary: DownloadSummary,
    failed: Vec<FailedDownload>,
    collections: Vec<DownloadCollection>,
    /// `None` when the disk couldn't say.
    free_bytes: Option<u64>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Changed,
    /// The answer to the load numbered `.0`.
    Loaded(u64, Result<Overview, String>),
    Settings(Result<(DownloadQuality, bool), String>),
    Active(HashMap<String, ActiveDownload>),
    RetryFailed,
    Remove(CollectionKind, String),
    SetQuality(DownloadQuality),
    SetWifiOnly(bool),
    /// Asks to confirm removing every download.
    RemoveAll,
    ConfirmRemoveAll,
    CancelRemoveAll,
    Done(Result<(), String>),
    /// A collection asked for its page; the app handles it.
    Open(Page),
}

pub struct DownloadsScreen {
    account: AccountId,
    key: u64,
    /// Numbers the latest load; answers to older ones are dropped.
    query: u64,
    overview: Option<Overview>,
    quality: Option<DownloadQuality>,
    wifi_only: Option<bool>,
    active: Vec<ActiveDownload>,
    confirming_remove_all: bool,
    error: Option<String>,
}

impl DownloadsScreen {
    pub fn new(account: AccountId, key: u64) -> Self {
        Self {
            account,
            key,
            query: 0,
            overview: None,
            quality: None,
            wifi_only: None,
            active: Vec::new(),
            confirming_remove_all: false,
            error: None,
        }
    }

    pub fn update(&mut self, message: Message, services: &Services) -> Task<Message> {
        let downloads = services.downloads.clone();
        let account = self.account;
        match message {
            Message::Changed => {
                self.query += 1;
                let query = self.query;
                let load = {
                    let downloads = downloads.clone();
                    Task::perform(
                        async move { overview(&downloads, account).await },
                        move |result| Message::Loaded(query, result.map_err(|e| e.to_string())),
                    )
                };
                if self.quality.is_some() {
                    return load;
                }
                let settings = Task::perform(
                    async move {
                        let quality = downloads.quality().await?;
                        let wifi_only = downloads.wifi_only().await?;
                        Ok::<_, StoreError>((quality, wifi_only))
                    },
                    |result| Message::Settings(result.map_err(|e| e.to_string())),
                );
                Task::batch([load, settings])
            }
            Message::RetryFailed => done(async move { downloads.retry_failed(account).await }),
            Message::Remove(kind, id) => {
                done(async move { downloads.set_downloaded(account, kind, &id, false).await })
            }
            Message::SetQuality(quality) => {
                self.quality = Some(quality);
                done(async move { downloads.set_quality(quality).await })
            }
            Message::SetWifiOnly(on) => {
                self.wifi_only = Some(on);
                done(async move { downloads.set_wifi_only(on).await })
            }
            Message::ConfirmRemoveAll => {
                self.confirming_remove_all = false;
                done(async move { downloads.remove_all(account).await })
            }
            message => {
                self.apply(message);
                Task::none()
            }
        }
    }

    /// Handles the messages that need no services.
    fn apply(&mut self, message: Message) {
        match message {
            Message::Loaded(query, _) if query != self.query => {}
            Message::Loaded(_, Ok(overview)) => {
                self.overview = Some(overview);
                self.error = None;
            }
            Message::Loaded(_, Err(error)) | Message::Settings(Err(error)) => {
                self.error = Some(error);
            }
            Message::Settings(Ok((quality, wifi_only))) => {
                self.quality = self.quality.or(Some(quality));
                self.wifi_only = self.wifi_only.or(Some(wifi_only));
            }
            Message::Active(active) => self.active = active_rows(active),
            Message::RemoveAll => self.confirming_remove_all = true,
            Message::CancelRemoveAll => self.confirming_remove_all = false,
            Message::Done(result) => self.error = result.err(),
            Message::Changed
            | Message::RetryFailed
            | Message::Remove(..)
            | Message::SetQuality(_)
            | Message::SetWifiOnly(_)
            | Message::ConfirmRemoveAll
            | Message::Open(_) => {}
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let mut page = column![text("Downloads").size(24)].spacing(24).padding(16);
        if let Some(error) = &self.error {
            page = page.push(text(error).style(text::danger));
        }
        if let Some(overview) = &self.overview {
            page = page.push(storage_line(overview));
        }
        page = page.push(self.settings_view());
        if let Some(activity) = self.activity_view() {
            page = page.push(activity);
        }
        if let Some(overview) = &self.overview {
            if !overview.failed.is_empty() {
                page = page.push(failed_view(&overview.failed));
            }
            page = page.push(collections_view(&overview.collections));
            if !overview.collections.is_empty() || overview.summary.done > 0 {
                page = page.push(self.remove_all_view());
            }
        }
        scrollable(page).width(Fill).height(Fill).into()
    }

    fn settings_view(&self) -> Element<'_, Message> {
        let by_codec = |codec: Option<&str>| {
            row(DownloadQuality::ALL
                .into_iter()
                .filter(|quality| quality.codec() == codec)
                .map(|quality| quality_button(quality, self.quality)))
            .spacing(6)
        };
        let wifi_only = self.wifi_only.unwrap_or(false);
        let wifi_style = if wifi_only {
            button::primary
        } else {
            button::secondary
        };
        column![
            text("Quality").size(18),
            text("Applies to songs downloaded from now on.").style(muted),
            by_codec(None),
            by_codec(Some("opus")),
            by_codec(Some("aac")),
            Space::new().height(8),
            row![
                button(text("Wi-Fi only"))
                    .style(wifi_style)
                    .on_press_maybe(self.wifi_only.map(|on| Message::SetWifiOnly(!on))),
                text("Other connections wait until Wi-Fi is back.").style(muted),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        ]
        .spacing(8)
        .into()
    }

    /// Songs downloading now and how many wait; `None` when nothing is under way.
    fn activity_view(&self) -> Option<Element<'_, Message>> {
        let waiting = self
            .overview
            .as_ref()
            .map_or(0, |overview| overview.summary.queued);
        if self.active.is_empty() && waiting == 0 {
            return None;
        }
        let mut section = column![text("Downloading").size(18)].spacing(8);
        for active in &self.active {
            section = section.push(
                column![
                    row![
                        container(text(&active.name).wrapping(text::Wrapping::None))
                            .width(Fill)
                            .clip(true),
                        text(progress_text(active)).size(13).style(muted),
                    ]
                    .spacing(12),
                    progress_bar(0.0..=1.0, fraction(active).unwrap_or(0.0)).girth(6),
                ]
                .spacing(4),
            );
        }
        if waiting > 0 {
            section = section.push(text(waiting_text(waiting)).style(muted));
        }
        Some(section.into())
    }

    fn remove_all_view(&self) -> Element<'_, Message> {
        if self.confirming_remove_all {
            row![
                text("Remove every download and delete its files?"),
                button(text("Remove all"))
                    .style(button::danger)
                    .on_press(Message::ConfirmRemoveAll),
                button(text("Cancel"))
                    .style(button::secondary)
                    .on_press(Message::CancelRemoveAll),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .into()
        } else {
            button(text("Remove all downloads"))
                .style(button::danger)
                .on_press(Message::RemoveAll)
                .into()
        }
    }

    pub fn subscription(&self, services: &Services) -> Subscription<Message> {
        Subscription::batch([
            download_changes(
                ("downloads-screen", self.account, self.key),
                &services.store,
            )
            .map(|_| Message::Changed),
            // Collections show their album's or playlist's current name.
            library_changes(
                ("downloads-screen-library", self.account, self.key),
                &services.store,
            )
            .map(|_| Message::Changed),
            throttled_watch(
                ("downloads-active", self.account, self.key),
                services.downloads.active(),
                PROGRESS_INTERVAL,
            )
            .map(Message::Active),
        ])
    }
}

async fn overview(downloads: &Downloads, account: AccountId) -> Result<Overview, StoreError> {
    let summary = downloads.summary(account).await?;
    let failed = downloads.failed(account).await?;
    let collections = downloads.collections(account).await?;
    let free_bytes = match downloads.free_bytes().await {
        Ok(free) => Some(free),
        Err(error) => {
            tracing::warn!("couldn't read the free disk space: {error}");
            None
        }
    };
    Ok(Overview {
        summary,
        failed,
        collections,
        free_bytes,
    })
}

fn done(
    work: impl std::future::Future<Output = Result<(), StoreError>> + Send + 'static,
) -> Task<Message> {
    Task::perform(work, |result| {
        Message::Done(result.map_err(|e| e.to_string()))
    })
}

fn quality_button(
    quality: DownloadQuality,
    chosen: Option<DownloadQuality>,
) -> Element<'static, Message> {
    let style = if chosen == Some(quality) {
        button::primary
    } else {
        button::secondary
    };
    button(text(quality.label()).size(13))
        .style(style)
        .on_press(Message::SetQuality(quality))
        .into()
}

fn storage_line(overview: &Overview) -> Element<'_, Message> {
    let used = format_size(overview.summary.done_bytes.max(0) as u64);
    let line = match overview.free_bytes {
        Some(free) => format!("{used} used · {} free", format_size(free)),
        None => format!("{used} used"),
    };
    text(line).style(muted).into()
}

fn failed_view(failed: &[FailedDownload]) -> Element<'_, Message> {
    let header = row![
        text(failed_title(failed.len())).size(18).width(Fill),
        button(text("Retry"))
            .style(button::secondary)
            .on_press(Message::RetryFailed),
    ]
    .align_y(Alignment::Center);
    let rows = failed.iter().map(|song| {
        let name = song
            .name
            .as_deref()
            .unwrap_or("A song no longer in your library");
        let mut lines = column![text(name)].spacing(2);
        if let Some(artists) = song.artist_names.as_deref().filter(|a| !a.is_empty()) {
            lines = lines.push(text(artists).size(13).style(muted));
        }
        lines = lines.push(
            text(song.failure.as_deref().unwrap_or("Unknown error."))
                .size(13)
                .style(text::danger),
        );
        lines.into()
    });
    column![header, column(rows).spacing(10)].spacing(8).into()
}

fn collections_view(collections: &[DownloadCollection]) -> Element<'_, Message> {
    let mut section = column![text("Downloaded").size(18)].spacing(8);
    if collections.is_empty() {
        return section
            .push(
                text(
                    "Nothing yet. Download an album, a playlist or your Favourites from its page.",
                )
                .style(muted),
            )
            .into();
    }
    for collection in collections {
        let name = button(text(collection_name(collection)))
            .padding(0)
            .style(button::text)
            .on_press_maybe(collection_page(collection).map(Message::Open));
        section = section.push(
            row![
                column![
                    name,
                    text(kind_label(collection.kind)).size(13).style(muted)
                ]
                .spacing(2)
                .width(Fill),
                button(text("Remove"))
                    .style(button::secondary)
                    .on_press(Message::Remove(collection.kind, collection.id.clone())),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        );
    }
    section.into()
}

/// The songs downloading now, in a steady order.
fn active_rows(active: HashMap<String, ActiveDownload>) -> Vec<ActiveDownload> {
    let mut rows: Vec<_> = active.into_values().collect();
    rows.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.track_id.cmp(&b.track_id))
    });
    rows
}

fn fraction(active: &ActiveDownload) -> Option<f32> {
    let total = active.total_bytes.filter(|&total| total > 0)?;
    Some((active.bytes as f64 / total as f64).clamp(0.0, 1.0) as f32)
}

/// `1.5 MB of 8.4 MB`, or only what has arrived when the size is unknown.
fn progress_text(active: &ActiveDownload) -> String {
    match active.total_bytes {
        Some(total) => format!("{} of {}", format_size(active.bytes), format_size(total)),
        None => format_size(active.bytes),
    }
}

fn waiting_text(count: u32) -> String {
    if count == 1 {
        "1 song waiting".to_string()
    } else {
        format!("{count} songs waiting")
    }
}

fn failed_title(count: usize) -> String {
    if count == 1 {
        "1 song failed".to_string()
    } else {
        format!("{count} songs failed")
    }
}

fn collection_name(collection: &DownloadCollection) -> String {
    match (collection.kind, &collection.name) {
        (CollectionKind::Favourites, _) => "Favourites".to_string(),
        (_, Some(name)) => name.clone(),
        (CollectionKind::Album, None) => "An album no longer in your library".to_string(),
        (CollectionKind::Playlist, None) => "A playlist no longer in your library".to_string(),
    }
}

fn kind_label(kind: CollectionKind) -> &'static str {
    match kind {
        CollectionKind::Album => "Album",
        CollectionKind::Playlist => "Playlist",
        CollectionKind::Favourites => "Favourite songs",
    }
}

/// The page a downloaded collection opens; none for Favourites, which is a section, or for
/// something no longer in the library.
fn collection_page(collection: &DownloadCollection) -> Option<Page> {
    let name = collection.name.clone()?;
    match collection.kind {
        CollectionKind::Album => Some(Page::Album(collection.id.clone())),
        CollectionKind::Playlist => Some(Page::Playlist {
            id: collection.id.clone(),
            name,
        }),
        CollectionKind::Favourites => None,
    }
}

/// A size in decimal units, as file managers show them: `999 B`, `1.5 MB`, `250 GB`.
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    // Steps up before rounding could show `1000 KB`.
    while value >= 999.5 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if value < 9.95 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// The download button of an album, a playlist or Favourites, with how many of its songs are on
/// disk. Pressing it again removes the download.
pub struct DownloadToggle {
    account: AccountId,
    kind: CollectionKind,
    id: String,
    key: u64,
    status: Option<CollectionStatus>,
    /// Numbers the latest load; answers to older ones are dropped.
    query: u64,
    busy: bool,
    error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum ToggleMessage {
    Changed,
    /// The answer to the load numbered `.0`.
    Loaded(u64, Result<CollectionStatus, String>),
    Set(bool),
    Done(Result<(), String>),
}

/// How the button reads for a collection's status.
#[derive(Debug, Clone, PartialEq)]
struct ToggleLook {
    label: &'static str,
    on: bool,
    /// How far the download got, and that in words, while songs are missing.
    progress: Option<(f32, String)>,
}

fn toggle_look(status: Option<CollectionStatus>) -> ToggleLook {
    match status {
        Some(status) if status.complete() => ToggleLook {
            label: "Downloaded",
            on: true,
            progress: None,
        },
        Some(status) if status.downloaded => ToggleLook {
            label: "Downloading",
            on: true,
            progress: Some((
                status.done as f32 / status.total.max(1) as f32,
                format!("{} of {} songs", status.done, status.total),
            )),
        },
        _ => ToggleLook {
            label: "Download",
            on: false,
            progress: None,
        },
    }
}

impl DownloadToggle {
    /// `key` is the key of the page that shows the button. `id` is ignored for Favourites.
    pub fn new(kind: CollectionKind, id: impl Into<String>, account: AccountId, key: u64) -> Self {
        Self {
            account,
            kind,
            id: id.into(),
            key,
            status: None,
            query: 0,
            busy: false,
            error: None,
        }
    }

    pub fn update(&mut self, message: ToggleMessage, downloads: &Downloads) -> Task<ToggleMessage> {
        let (downloads, account, kind, id) =
            (downloads.clone(), self.account, self.kind, self.id.clone());
        match message {
            ToggleMessage::Changed => {
                self.query += 1;
                let query = self.query;
                Task::perform(
                    async move { downloads.status(account, kind, &id).await },
                    move |result| ToggleMessage::Loaded(query, result.map_err(|e| e.to_string())),
                )
            }
            ToggleMessage::Set(on) => {
                if self.busy {
                    return Task::none();
                }
                self.busy = true;
                self.error = None;
                Task::perform(
                    async move { downloads.set_downloaded(account, kind, &id, on).await },
                    |result| ToggleMessage::Done(result.map_err(|e| e.to_string())),
                )
            }
            ToggleMessage::Done(result) => {
                self.busy = false;
                self.error = result.err();
                Task::done(ToggleMessage::Changed)
            }
            ToggleMessage::Loaded(..) => {
                self.loaded(message);
                Task::none()
            }
        }
    }

    fn loaded(&mut self, message: ToggleMessage) {
        match message {
            ToggleMessage::Loaded(query, _) if query != self.query => {}
            ToggleMessage::Loaded(_, Ok(status)) => self.status = Some(status),
            ToggleMessage::Loaded(_, Err(error)) => self.error = Some(error),
            _ => {}
        }
    }

    pub fn view(&self) -> Element<'_, ToggleMessage> {
        let look = toggle_look(self.status);
        let style = if look.on {
            button::primary
        } else {
            button::secondary
        };
        let mut content = row![button(text(look.label)).style(style).on_press_maybe(
            (self.status.is_some() && !self.busy).then_some(ToggleMessage::Set(!look.on))
        ),]
        .spacing(8)
        .align_y(Alignment::Center);
        if let Some((fraction, words)) = look.progress {
            content = content.push(
                column![
                    text(words).size(13).style(muted),
                    progress_bar(0.0..=1.0, fraction).girth(4),
                ]
                .spacing(2)
                .width(120),
            );
        }
        if let Some(error) = &self.error {
            content = content.push(text(error).size(13).style(text::danger));
        }
        content.into()
    }

    pub fn subscription(&self, store: &Store) -> Subscription<ToggleMessage> {
        download_changes(("download-toggle", self.account, self.key), store)
            .map(|_| ToggleMessage::Changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(downloaded: bool, total: u32, done: u32) -> Option<CollectionStatus> {
        Some(CollectionStatus {
            downloaded,
            total,
            done,
        })
    }

    fn active(name: &str, bytes: u64, total_bytes: Option<u64>) -> ActiveDownload {
        ActiveDownload {
            track_id: name.to_lowercase(),
            name: name.into(),
            bytes,
            total_bytes,
        }
    }

    fn empty_overview() -> Overview {
        Overview {
            summary: DownloadSummary::default(),
            failed: Vec::new(),
            collections: Vec::new(),
            free_bytes: Some(1),
        }
    }

    #[test]
    fn sizes_read_in_decimal_units() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(999), "999 B");
        assert_eq!(format_size(1_500), "1.5 KB");
        assert_eq!(format_size(12_345_678), "12 MB");
        assert_eq!(format_size(999_999), "1.0 MB");
        assert_eq!(format_size(1_500_000_000), "1.5 GB");
        assert_eq!(format_size(250_000_000_000), "250 GB");
    }

    #[test]
    fn the_button_offers_to_download_until_the_collection_is_downloaded() {
        let look = toggle_look(None);
        assert_eq!(
            (look.label, look.on, look.progress),
            ("Download", false, None)
        );
        let look = toggle_look(status(false, 12, 0));
        assert_eq!(
            (look.label, look.on, look.progress),
            ("Download", false, None)
        );
    }

    #[test]
    fn a_collection_with_missing_songs_shows_how_far_it_got() {
        let look = toggle_look(status(true, 12, 3));
        assert_eq!(look.label, "Downloading");
        assert!(look.on);
        assert_eq!(look.progress, Some((0.25, "3 of 12 songs".to_string())));
    }

    #[test]
    fn a_complete_collection_reads_downloaded() {
        let look = toggle_look(status(true, 12, 12));
        assert_eq!(
            (look.label, look.on, look.progress),
            ("Downloaded", true, None)
        );
        let empty = toggle_look(status(true, 0, 0));
        assert_eq!(empty.label, "Downloaded");
    }

    #[test]
    fn progress_shows_the_size_when_the_server_gave_one() {
        let known = active("Song", 1_500_000, Some(6_000_000));
        assert_eq!(progress_text(&known), "1.5 MB of 6.0 MB");
        assert_eq!(fraction(&known), Some(0.25));
        let unknown = active("Song", 1_500_000, None);
        assert_eq!(progress_text(&unknown), "1.5 MB");
        assert_eq!(fraction(&unknown), None);
        assert_eq!(fraction(&active("Song", 0, Some(0))), None);
    }

    #[test]
    fn songs_downloading_now_are_listed_by_name() {
        let rows = active_rows(HashMap::from([
            ("b".to_string(), active("B", 0, None)),
            ("a".to_string(), active("A", 0, None)),
        ]));
        let names: Vec<_> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["A", "B"]);
    }

    #[test]
    fn collections_are_named_and_open_their_page() {
        let album = DownloadCollection {
            kind: CollectionKind::Album,
            id: "a1".into(),
            name: Some("Album".into()),
            image_tag: None,
        };
        assert_eq!(collection_name(&album), "Album");
        assert_eq!(collection_page(&album), Some(Page::Album("a1".into())));

        let gone = DownloadCollection {
            name: None,
            ..album.clone()
        };
        assert_eq!(collection_name(&gone), "An album no longer in your library");
        assert_eq!(collection_page(&gone), None);

        let playlist = DownloadCollection {
            kind: CollectionKind::Playlist,
            id: "p1".into(),
            name: Some("Mix".into()),
            image_tag: None,
        };
        assert_eq!(
            collection_page(&playlist),
            Some(Page::Playlist {
                id: "p1".into(),
                name: "Mix".into(),
            })
        );

        let favourites = DownloadCollection {
            kind: CollectionKind::Favourites,
            id: String::new(),
            name: None,
            image_tag: None,
        };
        assert_eq!(collection_name(&favourites), "Favourites");
        assert_eq!(collection_page(&favourites), None);
    }

    #[test]
    fn counts_are_worded_in_the_singular_and_plural() {
        assert_eq!(waiting_text(1), "1 song waiting");
        assert_eq!(waiting_text(4), "4 songs waiting");
        assert_eq!(failed_title(1), "1 song failed");
        assert_eq!(failed_title(2), "2 songs failed");
    }

    #[test]
    fn removing_everything_asks_first() {
        let mut screen = DownloadsScreen::new(1, 1);
        screen.apply(Message::RemoveAll);
        assert!(screen.confirming_remove_all);
        screen.apply(Message::CancelRemoveAll);
        assert!(!screen.confirming_remove_all);
    }

    #[test]
    fn an_answer_to_an_older_load_is_dropped() {
        let mut screen = DownloadsScreen::new(1, 1);
        screen.query = 2;
        screen.apply(Message::Loaded(1, Ok(empty_overview())));
        assert!(screen.overview.is_none());
        screen.apply(Message::Loaded(2, Ok(empty_overview())));
        assert!(screen.overview.is_some());
    }

    #[test]
    fn saved_settings_do_not_undo_a_choice_made_while_they_loaded() {
        let mut screen = DownloadsScreen::new(1, 1);
        screen.quality = Some(DownloadQuality::Opus192);
        screen.apply(Message::Settings(Ok((DownloadQuality::Original, true))));
        assert_eq!(screen.quality, Some(DownloadQuality::Opus192));
        assert_eq!(screen.wifi_only, Some(true));
    }

    #[test]
    fn a_failed_change_shows_until_the_next_one_succeeds() {
        let mut screen = DownloadsScreen::new(1, 1);
        screen.apply(Message::Done(Err("disk full".into())));
        assert_eq!(screen.error.as_deref(), Some("disk full"));
        screen.apply(Message::Done(Ok(())));
        assert_eq!(screen.error, None);
    }

    #[test]
    fn the_toggle_drops_an_answer_to_an_older_load() {
        let mut toggle = DownloadToggle::new(CollectionKind::Album, "a1", 1, 1);
        toggle.query = 2;
        toggle.loaded(ToggleMessage::Loaded(1, Ok(status(true, 1, 1).unwrap())));
        assert_eq!(toggle.status, None);
        toggle.loaded(ToggleMessage::Loaded(2, Ok(status(true, 1, 1).unwrap())));
        assert_eq!(toggle.status, status(true, 1, 1));
    }
}
