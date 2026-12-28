//! Every playlist, as a list.

use futures::FutureExt;
use futures::future::BoxFuture;
use iced::Element;
use iced::widget::image::Handle;
use lira_core::model::AccountId;
use lira_core::playability::Playability;
use lira_core::store::library::PlaylistSummary;
use lira_core::store::{Store, StoreError};

use crate::covers::CoverKey;
use crate::library::{
    self, LIST, LibraryList, ROW_COVER_SIZE, Source, count_label, image_key, media_row,
};
use crate::navigation::Page;
use crate::widget::track_row::format_duration;

pub type Message = library::Message<PlaylistSummary>;
pub type Screen = LibraryList<Playlists>;

#[derive(Debug, Clone, Copy, Default)]
pub struct Playlists {
    pub downloaded_only: bool,
}

impl Source for Playlists {
    type Item = PlaylistSummary;

    fn layout(&self) -> crate::widget::virtual_list::Layout {
        LIST
    }

    fn empty(&self) -> &'static str {
        "No playlists yet."
    }

    fn count(
        &self,
        store: Store,
        account: AccountId,
    ) -> BoxFuture<'static, Result<i64, StoreError>> {
        let downloaded = self.downloaded_only;
        async move { store.count_playlists(account, downloaded).await }.boxed()
    }

    fn page(
        &self,
        store: Store,
        account: AccountId,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'static, Result<Vec<PlaylistSummary>, StoreError>> {
        let downloaded = self.downloaded_only;
        async move { store.playlists(account, downloaded, offset, limit).await }.boxed()
    }

    fn cover(&self, summary: &PlaylistSummary) -> Option<CoverKey> {
        cover_key(summary)
    }

    fn row<'a>(
        &self,
        _index: usize,
        summary: &'a PlaylistSummary,
        cover: Option<&'a Handle>,
        _playability: &Playability,
    ) -> Element<'a, Message> {
        row(summary, cover).map(Message::Open)
    }

    fn downloaded_only(&self) -> Option<bool> {
        Some(self.downloaded_only)
    }

    fn set_downloaded_only(&mut self, on: bool) {
        self.downloaded_only = on;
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

pub fn row<'a>(summary: &'a PlaylistSummary, cover: Option<&'a Handle>) -> Element<'a, Page> {
    media_row(
        cover,
        &summary.playlist.name,
        Some(subtitle(summary)),
        page(summary),
    )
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
    async fn pages_summarise_each_playlist() {
        let (store, account) = test_store().await;
        store
            .upsert_playlists(account, vec![test_summary("p1", "Mix", 0, None).playlist])
            .await
            .unwrap();
        let source = Playlists::default();
        assert_eq!(source.count(store.clone(), account).await.unwrap(), 1);
        let page = source.page(store, account, 0, 10).await.unwrap();
        assert_eq!(page[0].playlist.id, "p1");
        assert_eq!(page[0].track_count, 0);
    }
}
