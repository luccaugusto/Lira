//! The "Add to playlist" picker: a modal that adds songs to a playlist chosen from the list, or
//! to a new one named in it. Local playlists take songs of any account; a Jellyfin playlist takes
//! only its own songs, so picking one for a selection with a local song offers a local copy
//! instead. It runs one change at a time; the app closes it when the change is made or on Cancel.

use iced::widget::{Id, button, column, container, row, scrollable, text, text_input};
use iced::{Alignment, Element, Fill, Task};
use lira_core::model::{AccountId, TrackRef};
use lira_core::playlists::{LocalPlaylists, PlaylistEditError, PlaylistEditor};
use lira_core::store::Store;
use lira_core::store::library::PlaylistSummary;

use crate::library::{count_label, muted};
use crate::services::Services;
use crate::widget::track_row::local_badge;

const WIDTH: f32 = 420.0;
const LIST_HEIGHT: f32 = 320.0;
pub const NAME_ID: &str = "playlist-picker-name";

#[derive(Debug, Clone)]
pub enum Message {
    Loaded(Result<Vec<(AccountId, PlaylistSummary)>, String>),
    NameChanged(String),
    Create,
    Pick(AccountId, String),
    /// Makes the local copy of the Jellyfin playlist awaiting confirmation.
    ConfirmCopy,
    CancelCopy,
    /// The change finished, with the playlist's id; the error is in words for the user.
    Done(Result<String, String>),
    Cancel,
}

/// A Jellyfin playlist picked for songs it can't hold.
struct PendingCopy {
    account: AccountId,
    id: String,
    name: String,
}

pub struct PlaylistPicker {
    signed_in: Option<AccountId>,
    local: AccountId,
    tracks: Vec<TrackRef>,
    playlists: Option<Result<Vec<(AccountId, PlaylistSummary)>, String>>,
    name: String,
    working: bool,
    error: Option<String>,
    copy: Option<PendingCopy>,
}

impl PlaylistPicker {
    /// The picker for adding `tracks`, and the task that lists the playlists to pick from: the
    /// `signed_in` account's and the `local` account's.
    pub fn open(
        signed_in: Option<AccountId>,
        local: AccountId,
        tracks: Vec<TrackRef>,
        store: &Store,
    ) -> (Self, Task<Message>) {
        let picker = Self {
            signed_in,
            local,
            tracks,
            playlists: None,
            name: String::new(),
            working: false,
            error: None,
            copy: None,
        };
        let store = store.clone();
        let load = Task::perform(
            async move {
                store
                    .playlists_of_both(signed_in, local, false, 0, -1)
                    .await
            },
            |result| Message::Loaded(result.map_err(|error| error.to_string())),
        );
        (picker, load)
    }

    pub fn is_working(&self) -> bool {
        self.working
    }

    pub fn update(&mut self, message: Message, services: &Services) -> Task<Message> {
        self.apply(message, &services.playlists, &services.local_playlists)
    }

    fn has_local(&self) -> bool {
        self.tracks.iter().any(|track| track.account == self.local)
    }

    /// Whether Create makes a local playlist: for a local song, or with no Jellyfin account.
    fn creates_local(&self) -> bool {
        self.has_local() || self.signed_in.is_none()
    }

    fn ids(&self) -> Vec<String> {
        self.tracks.iter().map(|track| track.id.clone()).collect()
    }

    fn apply(
        &mut self,
        message: Message,
        editor: &PlaylistEditor,
        local: &LocalPlaylists,
    ) -> Task<Message> {
        match message {
            Message::Loaded(result) => {
                self.playlists = Some(result);
                Task::none()
            }
            Message::NameChanged(name) => {
                self.name = name;
                self.error = None;
                Task::none()
            }
            Message::Create => {
                let name = self.name.trim().to_owned();
                if self.working || name.is_empty() {
                    return Task::none();
                }
                self.start();
                if let (false, Some(account)) = (self.creates_local(), self.signed_in) {
                    let (editor, ids) = (editor.clone(), self.ids());
                    return Task::perform(
                        async move { editor.create(account, &name, &ids).await },
                        |result| Message::Done(result.map_err(|error| error.to_string())),
                    );
                }
                let (local, tracks) = (local.clone(), self.tracks.clone());
                Task::perform(
                    async move { local.create(&name, &tracks).await },
                    |result| Message::Done(result.map_err(|error| error.to_string())),
                )
            }
            Message::Pick(account, playlist_id) => {
                if self.working || self.copy.is_some() {
                    return Task::none();
                }
                if account == self.local {
                    self.start();
                    let (local, tracks) = (local.clone(), self.tracks.clone());
                    return Task::perform(
                        async move {
                            local.add(&playlist_id, &tracks).await?;
                            Ok::<_, lira_core::store::StoreError>(playlist_id)
                        },
                        |result| Message::Done(result.map_err(|error| error.to_string())),
                    );
                }
                if self.has_local() {
                    let name = self.playlist_name(account, &playlist_id);
                    self.copy = Some(PendingCopy {
                        account,
                        id: playlist_id,
                        name,
                    });
                    self.error = None;
                    return Task::none();
                }
                self.start();
                let (editor, ids) = (editor.clone(), self.ids());
                Task::perform(
                    async move {
                        editor.add(account, &playlist_id, &ids).await?;
                        Ok::<_, PlaylistEditError>(playlist_id)
                    },
                    |result| Message::Done(result.map_err(|error| error.to_string())),
                )
            }
            Message::ConfirmCopy => {
                let Some(copy) = &self.copy else {
                    return Task::none();
                };
                if self.working {
                    return Task::none();
                }
                let (local, tracks) = (local.clone(), self.tracks.clone());
                let (account, id) = (copy.account, copy.id.clone());
                self.start();
                Task::perform(
                    async move { local.copy_with(account, &id, &tracks).await },
                    |result| Message::Done(result.map_err(|error| error.to_string())),
                )
            }
            Message::CancelCopy => {
                if !self.working {
                    self.copy = None;
                }
                Task::none()
            }
            Message::Done(Err(error)) => {
                self.working = false;
                self.error = Some(error);
                Task::none()
            }
            Message::Done(Ok(_)) | Message::Cancel => {
                self.working = false;
                Task::none()
            }
        }
    }

    fn playlist_name(&self, account: AccountId, id: &str) -> String {
        self.playlists
            .as_ref()
            .and_then(|loaded| loaded.as_ref().ok())
            .and_then(|playlists| {
                playlists
                    .iter()
                    .find(|(a, summary)| *a == account && summary.playlist.id == id)
            })
            .map(|(_, summary)| summary.playlist.name.clone())
            .unwrap_or_default()
    }

    fn start(&mut self) {
        self.working = true;
        self.error = None;
    }

    /// Jellyfin playlists can't be picked, nor one created, while not `online`.
    pub fn view(&self, online: bool) -> Element<'_, Message> {
        let ready = !self.working && self.copy.is_none();
        let can_create = ready && (online || self.creates_local());
        let create = (can_create && !self.name.trim().is_empty()).then_some(Message::Create);
        let placeholder = if self.creates_local() {
            "New local playlist name"
        } else {
            "New playlist name"
        };
        let name = row![
            text_input(placeholder, &self.name)
                .id(Id::new(NAME_ID))
                .on_input_maybe(can_create.then_some(Message::NameChanged))
                .on_submit_maybe(create.clone())
                .padding(8),
            button(text("Create")).on_press_maybe(create),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let list: Element<'_, Message> = match &self.playlists {
            None => text("Loading playlists…").style(muted).into(),
            Some(Err(error)) => text(error).style(text::danger).into(),
            Some(Ok(playlists)) if playlists.is_empty() => {
                text("No playlists yet.").style(muted).into()
            }
            Some(Ok(playlists)) => {
                scrollable(column(playlists.iter().map(|(account, summary)| {
                    let local = *account == self.local;
                    let lines = column![
                        text(&summary.playlist.name).wrapping(text::Wrapping::None),
                        text(count_label(summary.track_count, "song", "songs"))
                            .size(12)
                            .style(muted),
                    ]
                    .spacing(2);
                    let mut content = row![container(lines).width(Fill).clip(true)]
                        .spacing(8)
                        .align_y(Alignment::Center);
                    if local {
                        content = content.push(local_badge(1.0));
                    }
                    let pickable = ready && (local || online);
                    button(content)
                        .width(Fill)
                        .style(button::text)
                        .on_press_maybe(
                            pickable.then(|| Message::Pick(*account, summary.playlist.id.clone())),
                        )
                        .into()
                })))
                .height(LIST_HEIGHT)
                .into()
            }
        };

        let mut content = column![
            text("Add to playlist").size(20),
            text(count_label(self.tracks.len() as i64, "song", "songs")).style(muted),
            name,
        ]
        .spacing(12);
        if let Some(copy) = &self.copy {
            content = content.push(self.copy_warning(copy));
        }
        if let Some(error) = &self.error {
            content = content.push(text(error).style(text::danger));
        }
        if self.working {
            content = content.push(text("Saving…").style(muted));
        }
        let cancel = button(text("Cancel"))
            .style(button::secondary)
            .on_press_maybe((!self.working).then_some(Message::Cancel));
        content = content
            .push(list)
            .push(container(cancel).width(Fill).align_right(Fill));

        container(content)
            .width(WIDTH)
            .padding(16)
            .style(container::bordered_box)
            .into()
    }

    fn copy_warning<'a>(&self, copy: &'a PendingCopy) -> Element<'a, Message> {
        let added = if self.tracks.len() == 1 {
            "this song"
        } else {
            "these songs"
        };
        let idle = !self.working;
        container(
            column![
                text(copy_warning(&copy.name, added)),
                row![
                    button(text("Make a local copy"))
                        .on_press_maybe(idle.then_some(Message::ConfirmCopy)),
                    button(text("Cancel"))
                        .style(button::secondary)
                        .on_press_maybe(idle.then_some(Message::CancelCopy)),
                ]
                .spacing(8),
            ]
            .spacing(8),
        )
        .padding(8)
        .style(container::bordered_box)
        .into()
    }
}

fn copy_warning(name: &str, added: &str) -> String {
    format!(
        "Jellyfin playlists can't hold local files. Lira will make a local copy, \
         '{name} (local)', with {added} added. The Jellyfin playlist stays as it is, so \
         you'll have two versions."
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use lira_core::server::{PlaylistServer, ServerError};

    use super::*;
    use crate::library::test_store;

    struct Unreachable;

    #[async_trait::async_trait]
    impl PlaylistServer for Unreachable {
        async fn create(&self, _: &str, _: &[String]) -> Result<String, ServerError> {
            Err(ServerError::Unreachable)
        }

        async fn add(&self, _: &str, _: &[String]) -> Result<(), ServerError> {
            Err(ServerError::Unreachable)
        }
    }

    struct Fixture {
        jellyfin: AccountId,
        local: AccountId,
        editor: PlaylistEditor,
        playlists: LocalPlaylists,
        store: Store,
    }

    impl Fixture {
        async fn new() -> Self {
            let (store, jellyfin) = test_store().await;
            Self {
                jellyfin,
                local: store.local_account().await.unwrap(),
                editor: PlaylistEditor::new(Arc::new(Unreachable), store.clone()),
                playlists: LocalPlaylists::new(store.clone()),
                store,
            }
        }

        fn picker(&self, signed_in: Option<AccountId>, accounts: &[AccountId]) -> PlaylistPicker {
            let tracks = accounts
                .iter()
                .enumerate()
                .map(|(i, &account)| TrackRef {
                    account,
                    id: format!("t{i}"),
                })
                .collect();
            let (mut picker, _) = PlaylistPicker::open(signed_in, self.local, tracks, &self.store);
            let summary = crate::screen::playlists::test_summary("p1", "Road trip", 2, None);
            let _ = self.apply(
                &mut picker,
                Message::Loaded(Ok(vec![(self.jellyfin, summary)])),
            );
            picker
        }

        fn apply(&self, picker: &mut PlaylistPicker, message: Message) -> Task<Message> {
            picker.apply(message, &self.editor, &self.playlists)
        }
    }

    #[tokio::test]
    async fn a_blank_name_creates_nothing() {
        let f = Fixture::new().await;
        let mut picker = f.picker(Some(f.jellyfin), &[f.jellyfin]);
        let _ = f.apply(&mut picker, Message::NameChanged("   ".into()));
        let _ = f.apply(&mut picker, Message::Create);
        assert!(!picker.is_working());
    }

    #[tokio::test]
    async fn one_change_runs_at_a_time_and_a_failure_allows_another_try() {
        let f = Fixture::new().await;
        let mut picker = f.picker(Some(f.jellyfin), &[f.jellyfin]);
        let _ = f.apply(&mut picker, Message::Pick(f.jellyfin, "p1".into()));
        assert!(picker.is_working());

        let _ = f.apply(
            &mut picker,
            Message::Done(Err("Couldn't reach the server.".into())),
        );
        assert!(!picker.is_working());
        assert_eq!(picker.error.as_deref(), Some("Couldn't reach the server."));

        let _ = f.apply(&mut picker, Message::NameChanged("Mix".into()));
        assert_eq!(picker.error, None);
        let _ = f.apply(&mut picker, Message::Create);
        assert!(picker.is_working());
    }

    #[tokio::test]
    async fn a_new_playlist_is_local_for_a_local_song_or_without_jellyfin() {
        let f = Fixture::new().await;
        assert!(!f.picker(Some(f.jellyfin), &[f.jellyfin]).creates_local());
        assert!(
            f.picker(Some(f.jellyfin), &[f.jellyfin, f.local])
                .creates_local()
        );
        assert!(f.picker(None, &[f.jellyfin]).creates_local());
    }

    #[tokio::test]
    async fn a_local_playlist_takes_any_song_at_once() {
        let f = Fixture::new().await;
        let mut picker = f.picker(Some(f.jellyfin), &[f.local, f.jellyfin]);
        let _ = f.apply(&mut picker, Message::Pick(f.local, "local-1".into()));
        assert!(picker.is_working());
        assert!(picker.copy.is_none());
    }

    #[tokio::test]
    async fn a_jellyfin_playlist_offers_a_local_copy_for_a_local_song() {
        let f = Fixture::new().await;
        let mut picker = f.picker(Some(f.jellyfin), &[f.local]);

        let _ = f.apply(&mut picker, Message::Pick(f.jellyfin, "p1".into()));
        assert!(
            !picker.is_working(),
            "nothing changes before the copy is confirmed"
        );
        let copy = picker.copy.as_ref().unwrap();
        assert_eq!((copy.account, copy.id.as_str()), (f.jellyfin, "p1"));
        assert_eq!(
            copy_warning(&copy.name, "this song"),
            "Jellyfin playlists can't hold local files. Lira will make a local copy, \
             'Road trip (local)', with this song added. The Jellyfin playlist stays as it is, \
             so you'll have two versions."
        );

        let _ = f.apply(&mut picker, Message::CancelCopy);
        assert!(picker.copy.is_none());

        let _ = f.apply(&mut picker, Message::Pick(f.jellyfin, "p1".into()));
        let _ = f.apply(&mut picker, Message::ConfirmCopy);
        assert!(picker.is_working());
    }
}
