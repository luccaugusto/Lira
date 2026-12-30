//! Every playlist, Jellyfin's then local ones, as a list, and the making of local playlists.

use futures::FutureExt;
use futures::future::BoxFuture;
use iced::widget::image::Handle;
use iced::widget::{button, column, row, text, text_input};
use iced::{Alignment, Element, Subscription, Task};
use lira_core::model::AccountId;
use lira_core::store::library::PlaylistSummary;
use lira_core::store::{Store, StoreError};

use crate::covers::CoverKey;
use crate::library::{
    self, LIST, LibraryList, ROW_COVER_SIZE, Source, badged_media_row, count_label, image_key,
};
use crate::navigation::Page;
use crate::services::Services;
use crate::widget::track_row::{SongStates, format_duration};

pub type Item = (AccountId, PlaylistSummary);
pub type ListMessage = library::Message<Item>;

#[derive(Debug, Clone)]
pub enum Message {
    List(ListMessage),
    NameChanged(String),
    Create,
    Created(Result<String, String>),
}

impl Message {
    /// The page a row asked for.
    pub fn opened(&self) -> Option<&Page> {
        match self {
            Message::List(ListMessage::Open(page)) => Some(page),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Playlists {
    pub signed_in: Option<AccountId>,
    pub local: AccountId,
    pub downloaded_only: bool,
}

impl Source for Playlists {
    type Item = Item;

    fn layout(&self) -> crate::widget::virtual_list::Layout {
        LIST
    }

    fn empty(&self) -> &'static str {
        "No playlists yet."
    }

    fn count(
        &self,
        store: Store,
        _account: AccountId,
    ) -> BoxFuture<'static, Result<i64, StoreError>> {
        let Playlists {
            signed_in,
            local,
            downloaded_only,
        } = *self;
        async move {
            store
                .count_playlists_of_both(signed_in, local, downloaded_only)
                .await
        }
        .boxed()
    }

    fn page(
        &self,
        store: Store,
        _account: AccountId,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'static, Result<Vec<Item>, StoreError>> {
        let Playlists {
            signed_in,
            local,
            downloaded_only,
        } = *self;
        async move {
            store
                .playlists_of_both(signed_in, local, downloaded_only, offset, limit)
                .await
        }
        .boxed()
    }

    fn cover(&self, (_, summary): &Item) -> Option<CoverKey> {
        cover_key(summary)
    }

    fn row<'a>(
        &self,
        _account: AccountId,
        _index: usize,
        (account, summary): &'a Item,
        cover: Option<&'a Handle>,
        _states: &SongStates,
    ) -> Element<'a, ListMessage> {
        badged_media_row(
            cover,
            &summary.playlist.name,
            Some(subtitle(summary)),
            Page::of(*account, page(summary)),
            *account == self.local,
        )
        .map(ListMessage::Open)
    }

    fn downloaded_only(&self) -> Option<bool> {
        Some(self.downloaded_only)
    }

    fn set_downloaded_only(&mut self, on: bool) {
        self.downloaded_only = on;
    }
}

/// The Playlists section: every playlist, and a field that names a new local one.
pub struct PlaylistsScreen {
    pub list: LibraryList<Playlists>,
    name: String,
    working: bool,
    error: Option<String>,
}

impl PlaylistsScreen {
    pub fn new(signed_in: Option<AccountId>, local: AccountId, key: u64) -> Self {
        let source = Playlists {
            signed_in,
            local,
            downloaded_only: false,
        };
        Self {
            list: LibraryList::new(source, signed_in.unwrap_or(local), key),
            name: String::new(),
            working: false,
            error: None,
        }
    }

    pub fn update(&mut self, message: Message, services: &Services) -> Task<Message> {
        match message {
            Message::List(message) => self.list.update(message, services).map(Message::List),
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
                self.working = true;
                self.error = None;
                let playlists = services.local_playlists.clone();
                Task::perform(
                    async move { playlists.create(&name, &[]).await },
                    |result| Message::Created(result.map_err(|e| e.to_string())),
                )
            }
            Message::Created(result) => {
                self.working = false;
                match result {
                    Ok(_) => self.name.clear(),
                    Err(error) => self.error = Some(error),
                }
                Task::none()
            }
        }
    }

    pub fn view<'a>(&'a self, states: &'a SongStates) -> Element<'a, Message> {
        let create = (!self.working && !self.name.trim().is_empty()).then_some(Message::Create);
        let mut header = column![
            row![
                text_input("New local playlist name", &self.name)
                    .on_input_maybe((!self.working).then_some(Message::NameChanged))
                    .on_submit_maybe(create.clone())
                    .padding(8),
                button(text("New local playlist")).on_press_maybe(create),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
        ]
        .spacing(4)
        .padding([8, 12]);
        if let Some(error) = &self.error {
            header = header.push(text(error).style(text::danger));
        }
        column![header, self.list.view(states).map(Message::List)].into()
    }

    pub fn subscription(&self, services: &Services) -> Subscription<Message> {
        self.list.subscription(services).map(Message::List)
    }

    pub fn restore_scroll<M: Send + 'static>(&self) -> Task<M> {
        self.list.restore_scroll()
    }
}

pub fn cover_key(summary: &PlaylistSummary) -> Option<CoverKey> {
    image_key(
        &summary.playlist.id,
        summary.playlist.image_tag.as_deref(),
        ROW_COVER_SIZE,
    )
}

/// `12 songs · 45:10`.
pub fn subtitle(summary: &PlaylistSummary) -> String {
    let songs = count_label(summary.track_count, "song", "songs");
    match summary.duration_ms {
        Some(duration) if summary.track_count > 0 => {
            format!("{songs} · {}", format_duration(duration))
        }
        _ => songs,
    }
}

pub fn page(summary: &PlaylistSummary) -> Page {
    Page::Playlist {
        id: summary.playlist.id.clone(),
        name: summary.playlist.name.clone(),
    }
}

#[cfg(test)]
pub fn test_summary(
    id: &str,
    name: &str,
    track_count: i64,
    duration_ms: Option<i64>,
) -> PlaylistSummary {
    PlaylistSummary {
        playlist: lira_core::model::Playlist {
            id: id.into(),
            name: name.into(),
            sort_name: name.to_lowercase(),
            image_tag: Some("tag".into()),
        },
        track_count,
        duration_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::test_store;

    #[test]
    fn the_subtitle_gives_count_and_length() {
        assert_eq!(
            subtitle(&test_summary("p", "Mix", 12, Some(2_710_000))),
            "12 songs · 45:10"
        );
        assert_eq!(
            subtitle(&test_summary("p", "Mix", 1, Some(60_000))),
            "1 song · 1:00"
        );
        assert_eq!(subtitle(&test_summary("p", "Mix", 0, None)), "0 songs");
    }

    #[test]
    fn a_row_opens_the_playlist_with_its_name() {
        assert_eq!(
            page(&test_summary("p1", "Mix", 3, None)),
            Page::Playlist {
                id: "p1".into(),
                name: "Mix".into()
            }
        );
    }

    #[tokio::test]
    async fn pages_list_jellyfin_playlists_then_local_ones() {
        let (store, account) = test_store().await;
        let local = store.local_account().await.unwrap();
        store
            .upsert_playlists(account, vec![test_summary("p1", "Zed", 0, None).playlist])
            .await
            .unwrap();
        lira_core::playlists::LocalPlaylists::new(store.clone())
            .create("Abc", &[])
            .await
            .unwrap();
        let source = Playlists {
            signed_in: Some(account),
            local,
            downloaded_only: false,
        };
        assert_eq!(source.count(store.clone(), account).await.unwrap(), 2);
        let page = source.page(store.clone(), account, 0, 10).await.unwrap();
        let listed: Vec<_> = page
            .iter()
            .map(|(a, summary)| (*a, summary.playlist.name.as_str()))
            .collect();
        assert_eq!(listed, [(account, "Zed"), (local, "Abc")]);

        let local_only = Playlists {
            signed_in: None,
            ..source
        };
        assert_eq!(local_only.count(store, local).await.unwrap(), 1);
    }
}
