//! The "Add to playlist" picker: a modal that adds songs to a playlist chosen from the list, or
//! to a new one named in it. It runs one change at a time; the app closes it when the change is
//! made or on Cancel.

use iced::widget::{Id, button, column, container, row, scrollable, text, text_input};
use iced::{Alignment, Element, Fill, Task};
use lira_core::model::AccountId;
use lira_core::playlists::{PlaylistEditError, PlaylistEditor};
use lira_core::store::Store;
use lira_core::store::library::PlaylistSummary;

use crate::library::{count_label, muted};
use crate::services::Services;

const WIDTH: f32 = 420.0;
const LIST_HEIGHT: f32 = 320.0;
pub const NAME_ID: &str = "playlist-picker-name";

#[derive(Debug, Clone)]
pub enum Message {
    Loaded(Result<Vec<PlaylistSummary>, String>),
    NameChanged(String),
    Create,
    Pick(String),
    /// The change finished, with the playlist's id; the error is in words for the user.
    Done(Result<String, String>),
    Cancel,
}

pub struct PlaylistPicker {
    account: AccountId,
    track_ids: Vec<String>,
    playlists: Option<Result<Vec<PlaylistSummary>, String>>,
    name: String,
    working: bool,
    error: Option<String>,
}

impl PlaylistPicker {
    /// The picker for adding `track_ids`, and the task that lists the playlists to pick from.
    pub fn open(account: AccountId, track_ids: Vec<String>, store: &Store) -> (Self, Task<Message>) {
        let picker = Self {
            account,
            track_ids,
            playlists: None,
            name: String::new(),
            working: false,
            error: None,
        };
        let store = store.clone();
        let load = Task::perform(
            async move { store.playlists(account, false, 0, -1).await },
            |result| Message::Loaded(result.map_err(|error| error.to_string())),
        );
        (picker, load)
    }

    pub fn is_working(&self) -> bool {
        self.working
    }

    pub fn update(&mut self, message: Message, services: &Services) -> Task<Message> {
        self.apply(message, &services.playlists)
    }

    fn apply(&mut self, message: Message, editor: &PlaylistEditor) -> Task<Message> {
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
                let (editor, account, ids) =
                    (editor.clone(), self.account, self.track_ids.clone());
                Task::perform(
                    async move { editor.create(account, &name, &ids).await },
                    |result| Message::Done(result.map_err(|error| error.to_string())),
                )
            }
            Message::Pick(playlist_id) => {
                if self.working {
                    return Task::none();
                }
                self.start();
                let (editor, account, ids) =
                    (editor.clone(), self.account, self.track_ids.clone());
                Task::perform(
                    async move {
                        editor.add(account, &playlist_id, &ids).await?;
                        Ok::<_, PlaylistEditError>(playlist_id)
                    },
                    |result| Message::Done(result.map_err(|error| error.to_string())),
                )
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

    fn start(&mut self) {
        self.working = true;
        self.error = None;
    }

    /// Nothing can be picked or created when not `editable`.
    pub fn view(&self, editable: bool) -> Element<'_, Message> {
        let ready = editable && !self.working;
        let create = (ready && !self.name.trim().is_empty()).then_some(Message::Create);
        let name = row![
            text_input("New playlist name", &self.name)
                .id(Id::new(NAME_ID))
                .on_input_maybe(ready.then_some(Message::NameChanged))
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
            Some(Ok(playlists)) => scrollable(column(playlists.iter().map(|summary| {
                let lines = column![
                    text(&summary.playlist.name).wrapping(text::Wrapping::None),
                    text(count_label(summary.track_count, "song", "songs"))
                        .size(12)
                        .style(muted),
                ]
                .spacing(2);
                button(container(lines).width(Fill).clip(true))
                    .width(Fill)
                    .style(button::text)
                    .on_press_maybe(ready.then(|| Message::Pick(summary.playlist.id.clone())))
                    .into()
            })))
            .height(LIST_HEIGHT)
            .into(),
        };

        let mut content = column![
            text("Add to playlist").size(20),
            text(count_label(self.track_ids.len() as i64, "song", "songs")).style(muted),
            name,
        ]
        .spacing(12);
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

    async fn picker() -> (PlaylistPicker, PlaylistEditor) {
        let (store, account) = test_store().await;
        let editor = PlaylistEditor::new(Arc::new(Unreachable), store.clone());
        let (picker, _) = PlaylistPicker::open(account, vec!["t1".into()], &store);
        (picker, editor)
    }

    #[tokio::test]
    async fn a_blank_name_creates_nothing() {
        let (mut picker, editor) = picker().await;
        let _ = picker.apply(Message::NameChanged("   ".into()), &editor);
        let _ = picker.apply(Message::Create, &editor);
        assert!(!picker.is_working());
    }

    #[tokio::test]
    async fn one_change_runs_at_a_time_and_a_failure_allows_another_try() {
        let (mut picker, editor) = picker().await;
        let _ = picker.apply(Message::Pick("p1".into()), &editor);
        assert!(picker.is_working());

        let _ = picker.apply(
            Message::Done(Err("Couldn't reach the server.".into())),
            &editor,
        );
        assert!(!picker.is_working());
        assert_eq!(picker.error.as_deref(), Some("Couldn't reach the server."));

        let _ = picker.apply(Message::NameChanged("Mix".into()), &editor);
        assert_eq!(picker.error, None);
        let _ = picker.apply(Message::Create, &editor);
        assert!(picker.is_working());
    }
}
