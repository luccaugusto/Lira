//! Search results for what is typed in the top bar: artists, albums and songs.

use std::time::Duration;

use iced::widget::{Space, column, container, scrollable, text};
use iced::{Element, Fill, Subscription, Task};
use lira_core::model::{AccountId, SourcedTrack};
use lira_core::store::Store;
use lira_core::store::search::SearchResults;

use crate::covers::{CoverCache, CoverKey};
use crate::library::library_changes;
use crate::message::{Edit, Playback};
use crate::navigation::Page;
use crate::screen::{albums, artists};
use crate::services::Services;
use crate::widget::cover::{self, Covers};
use crate::widget::track_row::{self, SongStates, song_row};

/// How long typing must pause before the search runs.
pub const DEBOUNCE: Duration = Duration::from_millis(150);

/// Tells the latest of a burst of events from the ones it replaced.
#[derive(Debug, Default)]
pub struct Debounce {
    latest: u64,
}

impl Debounce {
    /// Starts a new event, replacing every earlier one.
    pub fn next(&mut self) -> u64 {
        self.latest += 1;
        self.latest
    }

    pub fn is_latest(&self, event: u64) -> bool {
        event == self.latest
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    QueryChanged(String),
    /// The pause after the typing that made event `.0` is over.
    Settled(u64),
    /// The library changed.
    Changed,
    Results(u64, Result<SearchResults, String>),
    Cover(cover::Loaded),
    Open(Page),
    /// A tap on the found song `.0`.
    Play(usize),
    /// A change to what plays; the app handles it.
    Playback(Playback),
    /// A change to the library on the server; the app handles it.
    Edit(Edit),
}

pub struct Search {
    account: AccountId,
    key: u64,
    query: String,
    debounce: Debounce,
    results: SearchResults,
    error: Option<String>,
    covers: Covers,
}

impl Search {
    pub fn new(query: String, account: AccountId, key: u64) -> Self {
        Self {
            account,
            key,
            query,
            debounce: Debounce::default(),
            results: SearchResults::default(),
            error: None,
            covers: Covers::default(),
        }
    }

    /// Shows the covers of local items.
    pub fn local_covers(mut self) -> Self {
        self.covers = Covers::local();
        self
    }

    pub fn update(&mut self, message: Message, services: &Services) -> Task<Message> {
        self.apply(message, &services.store, &services.covers)
    }

    fn apply(&mut self, message: Message, store: &Store, covers: &CoverCache) -> Task<Message> {
        match message {
            Message::QueryChanged(query) => {
                self.query = query;
                let event = self.debounce.next();
                if self.query.trim().is_empty() {
                    self.results = SearchResults::default();
                    self.error = None;
                    return self.covers.show([], covers).map(Message::Cover);
                }
                Task::perform(tokio::time::sleep(DEBOUNCE), move |()| {
                    Message::Settled(event)
                })
            }
            Message::Settled(event) if self.debounce.is_latest(event) => self.run(event, store),
            Message::Settled(_) => Task::none(),
            Message::Changed => {
                if self.query.trim().is_empty() {
                    return Task::none();
                }
                let event = self.debounce.next();
                self.run(event, store)
            }
            Message::Results(event, _) if !self.debounce.is_latest(event) => Task::none(),
            Message::Results(_, Ok(results)) => {
                self.error = None;
                self.results = results;
                self.covers
                    .show(cover_keys(&self.results), covers)
                    .map(Message::Cover)
            }
            Message::Results(_, Err(error)) => {
                self.error = Some(error);
                Task::none()
            }
            Message::Cover(loaded) => {
                self.covers.loaded(loaded);
                Task::none()
            }
            Message::Play(index) => match search_play(self.account, &self.results, index) {
                Some(playback) => Task::done(Message::Playback(playback)),
                None => Task::none(),
            },
            Message::Open(_) | Message::Playback(_) | Message::Edit(_) => Task::none(),
        }
    }

    fn run(&self, event: u64, store: &Store) -> Task<Message> {
        let (store, account, query) = (store.clone(), self.account, self.query.clone());
        Task::perform(
            async move { store.search(account, &query).await },
            move |result| Message::Results(event, result.map_err(|e| e.to_string())),
        )
    }

    pub fn view(&self, states: &SongStates) -> Element<'_, Message> {
        if let Some(error) = &self.error {
            return text(error).style(text::danger).into();
        }
        let results = &self.results;
        if results.artists.is_empty() && results.albums.is_empty() && results.tracks.is_empty() {
            return match self.query.trim().is_empty() {
                true => Space::new().into(),
                false => container(text("No results.")).center(Fill).into(),
            };
        }
        let mut content = column![].spacing(8).padding(16);
        if !results.artists.is_empty() {
            content =
                content
                    .push(text("Artists").size(20))
                    .push(column(results.artists.iter().map(|artist| {
                        let handle =
                            artists::cover_key(artist).and_then(|key| self.covers.get(&key));
                        artists::row(artist, handle).map(Message::Open)
                    })));
        }
        if !results.albums.is_empty() {
            content =
                content
                    .push(text("Albums").size(20))
                    .push(column(results.albums.iter().map(|album| {
                        let handle =
                            albums::row_cover_key(album).and_then(|key| self.covers.get(&key));
                        albums::row(album, handle).map(Message::Open)
                    })));
        }
        if !results.tracks.is_empty() {
            content = content.push(text("Songs").size(20)).push(column(
                results.tracks.iter().enumerate().map(|(index, track)| {
                    let handle = track_row::cover_key(track).and_then(|key| self.covers.get(&key));
                    song_row(self.account, track, states)
                        .cover(handle)
                        .on_press(Message::Play(index))
                        .on_add_to_queue(Message::Playback(Playback::AddToQueue(vec![
                            SourcedTrack::new(self.account, track.clone()),
                        ])))
                        .edits(states.can_edit(self.account), Message::Edit)
                        .into()
                }),
            ));
        }
        scrollable(content).width(Fill).height(Fill).into()
    }

    pub fn subscription(&self, services: &Services) -> Subscription<Message> {
        library_changes(("search", self.account, self.key), &services.store)
            .map(|_| Message::Changed)
    }
}

/// A found song plays on its own.
fn search_play(account: AccountId, results: &SearchResults, index: usize) -> Option<Playback> {
    Some(Playback::Play {
        tracks: vec![SourcedTrack::new(
            account,
            results.tracks.get(index)?.clone(),
        )],
        start: Some(0),
        source: "Search".into(),
    })
}

fn cover_keys(results: &SearchResults) -> Vec<CoverKey> {
    results
        .artists
        .iter()
        .filter_map(artists::cover_key)
        .chain(results.albums.iter().filter_map(albums::row_cover_key))
        .chain(results.tracks.iter().filter_map(track_row::cover_key))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::library::test_store;
    use crate::screen::albums::test_album;
    use crate::screen::songs::test_track;

    struct NoCovers;

    #[async_trait::async_trait]
    impl crate::covers::CoverSource for NoCovers {
        async fn fetch(&self, _: &CoverKey) -> anyhow::Result<Vec<u8>> {
            anyhow::bail!("no covers")
        }
    }

    fn cache() -> (tempfile::TempDir, CoverCache) {
        let dir = tempfile::tempdir().unwrap();
        let cache = CoverCache::new(dir.path(), Arc::new(NoCovers), None);
        (dir, cache)
    }

    #[test]
    fn only_the_latest_event_of_a_burst_counts() {
        let mut debounce = Debounce::default();
        let first = debounce.next();
        let second = debounce.next();
        assert!(!debounce.is_latest(first));
        assert!(debounce.is_latest(second));
    }

    #[tokio::test]
    async fn typing_again_before_the_pause_ends_drops_the_earlier_search() {
        let (store, account) = test_store().await;
        let (_dir, covers) = cache();
        let mut search = Search::new(String::new(), account, 1);

        let _ = search.apply(Message::QueryChanged("be".into()), &store, &covers);
        let stale = search.debounce.latest;
        let _ = search.apply(Message::QueryChanged("bea".into()), &store, &covers);
        assert!(!search.debounce.is_latest(stale));

        let mut found = SearchResults::default();
        found.albums.push(test_album("a1", "Abbey Road"));
        let _ = search.apply(Message::Results(stale, Ok(found.clone())), &store, &covers);
        assert!(search.results.albums.is_empty());
        let current = search.debounce.latest;
        let _ = search.apply(Message::Results(current, Ok(found)), &store, &covers);
        assert_eq!(search.results.albums.len(), 1);
    }

    #[tokio::test]
    async fn clearing_the_query_clears_the_results_and_cancels_pending_searches() {
        let (store, account) = test_store().await;
        let (_dir, covers) = cache();
        let mut search = Search::new("abbey".into(), account, 1);
        search
            .results
            .tracks
            .push(test_track("t1", "Come Together"));
        let pending = search.debounce.next();

        let _ = search.apply(Message::QueryChanged("  ".into()), &store, &covers);
        assert!(search.results.tracks.is_empty());
        assert!(!search.debounce.is_latest(pending));
    }

    #[test]
    fn a_found_song_plays_alone() {
        let mut results = SearchResults::default();
        results.tracks.push(test_track("t1", "Come Together"));
        results.tracks.push(test_track("t2", "Something"));
        assert_eq!(
            search_play(1, &results, 1),
            Some(Playback::Play {
                tracks: vec![SourcedTrack::new(1, test_track("t2", "Something"))],
                start: Some(0),
                source: "Search".into(),
            })
        );
        assert_eq!(search_play(1, &results, 2), None);
    }

    #[test]
    fn results_ask_for_every_kinds_covers() {
        let mut results = SearchResults::default();
        results.albums.push(test_album("a1", "Abbey Road"));
        results.tracks.push(test_track("t1", "Come Together"));
        let keys = cover_keys(&results);
        assert_eq!(keys.len(), 2);
        assert_eq!(
            keys[0],
            CoverKey::new("a1", "tag", crate::library::ROW_COVER_SIZE)
        );
    }
}
