use rand::Rng;
use rand::RngExt;
use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

/// One song in the queue. `uid` tells apart the same song queued twice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueEntry<T> {
    pub uid: i64,
    pub item: T,
}

/// The play queue as Spotify has it: songs added with "Add to queue" play first, in the order they were added,
/// then the rest of the album or playlist that was started (the source). Immutable: every change returns a new queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayQueue<T> {
    /// What the source is called, for "Next from: ...".
    pub source_name: Option<String>,
    /// The source's songs in their own order.
    pub source: Vec<QueueEntry<T>>,
    /// The order the source plays in, as indexes into `source`. In source order unless `shuffle` is on.
    pub order: Vec<usize>,
    /// Index in `order` of the source song reached last. It is the current song unless an added one is playing.
    pub position: usize,
    /// Added songs still to play.
    pub added: Vec<QueueEntry<T>>,
    /// The added song playing now.
    pub playing_added: Option<QueueEntry<T>>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub next_uid: i64,
}

impl<T> Default for PlayQueue<T> {
    fn default() -> Self {
        Self {
            source_name: None,
            source: Vec::new(),
            order: Vec::new(),
            position: 0,
            added: Vec::new(),
            playing_added: None,
            shuffle: false,
            repeat: RepeatMode::Off,
            next_uid: 0,
        }
    }
}

fn shuffled_without(len: usize, excluded: usize, rng: &mut impl Rng) -> Vec<usize> {
    let mut rest: Vec<usize> = (0..len).filter(|&i| i != excluded).collect();
    rest.shuffle(rng);
    rest
}

fn move_item<E>(list: &mut Vec<E>, from: usize, to: usize) {
    let item = list.remove(from);
    list.insert(to, item);
}

impl<T: Clone> PlayQueue<T> {
    pub fn current(&self) -> Option<&QueueEntry<T>> {
        self.playing_added
            .as_ref()
            .or_else(|| self.order.get(self.position).map(|&i| &self.source[i]))
    }

    /// Source songs already played, oldest first.
    pub fn history(&self) -> Vec<&QueueEntry<T>> {
        let end = if self.playing_added.is_some() {
            (self.position + 1).min(self.order.len())
        } else {
            self.position
        };
        self.order[..end].iter().map(|&i| &self.source[i]).collect()
    }

    /// Source songs still to play, the "Next from" part.
    pub fn upcoming(&self) -> Vec<&QueueEntry<T>> {
        self.order
            .iter()
            .skip(self.position + 1)
            .map(|&i| &self.source[i])
            .collect()
    }

    /// Everything in play order, as the player gets it.
    pub fn flat(&self) -> Vec<&QueueEntry<T>> {
        let mut flat = self.history();
        flat.extend(self.current());
        flat.extend(self.added.iter());
        flat.extend(self.upcoming());
        flat
    }

    /// Index of `current` in `flat`, or `None` when the queue is empty.
    pub fn current_index(&self) -> Option<usize> {
        self.current().map(|_| self.history().len())
    }

    pub fn has_next(&self) -> bool {
        self.current().is_some()
            && (!self.added.is_empty()
                || !self.upcoming().is_empty()
                || self.repeat != RepeatMode::Off)
    }

    /// The first entry after the current one whose song matches `predicate`, wrapping around when repeating all.
    pub fn next_where(&self, predicate: impl Fn(&T) -> bool) -> Option<&QueueEntry<T>> {
        let index = self.current_index()?;
        let flat = self.flat();
        let before = if self.repeat == RepeatMode::All {
            &flat[..index]
        } else {
            &[]
        };
        flat[index + 1..]
            .iter()
            .chain(before)
            .copied()
            .find(|entry| predicate(&entry.item))
    }

    /// Replaces the source with `items`, keeping the added songs. Starts at `start_index`, or at the first song;
    /// with shuffle on, the rest are shuffled, and without `start_index` the first song is random too.
    pub fn start(
        &self,
        items: Vec<T>,
        start_index: Option<usize>,
        source_name: Option<String>,
        rng: &mut impl Rng,
    ) -> Self {
        if items.is_empty() {
            return self.clone();
        }
        let len = items.len();
        let mut uid = self.next_uid;
        let source: Vec<QueueEntry<T>> = items
            .into_iter()
            .map(|item| {
                uid += 1;
                QueueEntry { uid: uid - 1, item }
            })
            .collect();
        let start = start_index.map(|i| i.min(len - 1));
        let (order, position) = if self.shuffle {
            let first = start.unwrap_or_else(|| rng.random_range(0..len));
            let mut order = vec![first];
            order.extend(shuffled_without(len, first, rng));
            (order, 0)
        } else {
            ((0..len).collect(), start.unwrap_or(0))
        };
        Self {
            source_name,
            source,
            order,
            position,
            playing_added: None,
            next_uid: uid,
            ..self.clone()
        }
    }

    /// Adds `items` after the songs added before. With nothing loaded, the first of them becomes the current song.
    pub fn add(&self, items: Vec<T>) -> Self {
        let mut queue = self.clone();
        for item in items {
            queue.added.push(QueueEntry {
                uid: queue.next_uid,
                item,
            });
            queue.next_uid += 1;
        }
        if queue.current().is_none() && !queue.added.is_empty() {
            queue.playing_added = Some(queue.added.remove(0));
        }
        queue
    }

    /// Makes the entry `uid` the current song. Added songs before it are dropped as skipped; going back to an
    /// earlier source song puts the added song that was playing back at the front of the added songs.
    pub fn move_to(&self, uid: i64) -> Self {
        if self.current().is_some_and(|c| c.uid == uid) {
            return self.clone();
        }
        if let Some(added_index) = self.added.iter().position(|e| e.uid == uid) {
            return Self {
                playing_added: Some(self.added[added_index].clone()),
                added: self.added[added_index + 1..].to_vec(),
                ..self.clone()
            };
        }
        let Some(order_index) = self.order.iter().position(|&i| self.source[i].uid == uid) else {
            return self.clone();
        };
        let added = match &self.playing_added {
            Some(playing) if order_index <= self.position => {
                let mut added = vec![playing.clone()];
                added.extend(self.added.iter().cloned());
                added
            }
            _ => self.added.clone(),
        };
        Self {
            position: order_index,
            playing_added: None,
            added,
            ..self.clone()
        }
    }

    /// Removes an added or upcoming song. The current song and the history stay.
    pub fn remove(&self, uid: i64) -> Self {
        if self.added.iter().any(|e| e.uid == uid) {
            return Self {
                added: self
                    .added
                    .iter()
                    .filter(|e| e.uid != uid)
                    .cloned()
                    .collect(),
                ..self.clone()
            };
        }
        if !self.upcoming().iter().any(|e| e.uid == uid) {
            return self.clone();
        }
        self.map_entries(|entry| (entry.uid != uid).then(|| entry.clone()))
    }

    /// Moves an added song from index `from` to `to` of `added`.
    pub fn move_added(&self, from: usize, to: usize) -> Self {
        if from >= self.added.len() || to >= self.added.len() {
            return self.clone();
        }
        let mut queue = self.clone();
        move_item(&mut queue.added, from, to);
        queue
    }

    /// Moves an upcoming song from index `from` to `to` of `upcoming`. Without shuffle this changes the source order too.
    pub fn move_upcoming(&self, from: usize, to: usize) -> Self {
        let count = self.order.len().saturating_sub(self.position + 1);
        if from >= count || to >= count {
            return self.clone();
        }
        let base = self.position + 1;
        let mut queue = self.clone();
        // Without shuffle, order is the identity, so moving within the source keeps it so.
        if self.shuffle {
            move_item(&mut queue.order, base + from, base + to);
        } else {
            move_item(&mut queue.source, base + from, base + to);
        }
        queue
    }

    /// Shuffle on keeps the current song and shuffles all the others after it; off goes back to source order from there.
    pub fn set_shuffle(&self, on: bool, rng: &mut impl Rng) -> Self {
        if on == self.shuffle {
            return self.clone();
        }
        if self.order.is_empty() {
            return Self {
                shuffle: on,
                ..self.clone()
            };
        }
        let anchor = self.order[self.position];
        if on {
            let mut order = vec![anchor];
            order.extend(shuffled_without(self.source.len(), anchor, rng));
            Self {
                shuffle: true,
                order,
                position: 0,
                ..self.clone()
            }
        } else {
            Self {
                shuffle: false,
                order: (0..self.source.len()).collect(),
                position: anchor,
                ..self.clone()
            }
        }
    }

    pub fn set_repeat(&self, mode: RepeatMode) -> Self {
        Self {
            repeat: mode,
            ..self.clone()
        }
    }

    /// Converts every song with `transform`, dropping those it returns `None` for. When the current source song is
    /// dropped, the next one takes its place.
    pub fn filter_map<R>(&self, transform: impl Fn(&T) -> Option<R>) -> PlayQueue<R> {
        self.map_entries(|entry| {
            transform(&entry.item).map(|item| QueueEntry {
                uid: entry.uid,
                item,
            })
        })
    }

    fn map_entries<R>(
        &self,
        transform: impl Fn(&QueueEntry<T>) -> Option<QueueEntry<R>>,
    ) -> PlayQueue<R> {
        let mut new_index: Vec<Option<usize>> = vec![None; self.source.len()];
        let mut new_source = Vec::with_capacity(self.source.len());
        for (i, entry) in self.source.iter().enumerate() {
            if let Some(mapped) = transform(entry) {
                new_index[i] = Some(new_source.len());
                new_source.push(mapped);
            }
        }
        let mapped_order: Vec<Option<usize>> = self.order.iter().map(|&i| new_index[i]).collect();
        let new_order: Vec<usize> = mapped_order.iter().flatten().copied().collect();
        let kept_before = mapped_order
            .iter()
            .take(self.position)
            .filter(|i| i.is_some())
            .count();
        let current_kept = mapped_order.get(self.position).is_some_and(Option::is_some);
        let new_position = if current_kept {
            kept_before
        } else if self.playing_added.is_some() {
            kept_before.saturating_sub(1)
        } else {
            kept_before
        }
        .min(new_order.len().saturating_sub(1));
        PlayQueue {
            source_name: self.source_name.clone(),
            source: new_source,
            order: new_order,
            position: new_position,
            added: self.added.iter().filter_map(&transform).collect(),
            playing_added: self.playing_added.as_ref().and_then(&transform),
            shuffle: self.shuffle,
            repeat: self.repeat,
            next_uid: self.next_uid,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    fn rng(seed: u64) -> StdRng {
        StdRng::seed_from_u64(seed)
    }

    fn album() -> Vec<String> {
        ["a", "b", "c", "d", "e"].map(String::from).to_vec()
    }

    fn strs(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn start(items: Vec<String>, index: Option<usize>, name: &str) -> PlayQueue<String> {
        PlayQueue::default().start(items, index, Some(name.into()), &mut rng(0))
    }

    fn items(entries: Vec<&QueueEntry<String>>) -> Vec<String> {
        entries.into_iter().map(|e| e.item.clone()).collect()
    }

    fn flat_items(q: &PlayQueue<String>) -> Vec<String> {
        items(q.flat())
    }

    fn current_item(q: &PlayQueue<String>) -> Option<String> {
        q.current().map(|e| e.item.clone())
    }

    fn added_items(q: &PlayQueue<String>) -> Vec<String> {
        q.added.iter().map(|e| e.item.clone()).collect()
    }

    fn uid_of(q: &PlayQueue<String>, item: &str) -> i64 {
        q.flat().iter().find(|e| e.item == item).unwrap().uid
    }

    /// Follows the player to the next song, as the player does on its own.
    fn next(q: &PlayQueue<String>) -> PlayQueue<String> {
        q.move_to(q.flat()[q.current_index().unwrap() + 1].uid)
    }

    fn previous(q: &PlayQueue<String>) -> PlayQueue<String> {
        q.move_to(q.flat()[q.current_index().unwrap() - 1].uid)
    }

    #[test]
    fn start_plays_from_the_chosen_song() {
        let queue = start(album(), Some(2), "Album");
        assert_eq!(current_item(&queue).as_deref(), Some("c"));
        assert_eq!(items(queue.history()), strs(&["a", "b"]));
        assert_eq!(items(queue.upcoming()), strs(&["d", "e"]));
        assert_eq!(queue.current_index(), Some(2));
    }

    #[test]
    fn added_songs_play_before_the_rest_of_the_source_in_the_order_added() {
        let queue = start(album(), Some(0), "Album")
            .add(strs(&["x"]))
            .add(strs(&["y"]));
        assert_eq!(
            flat_items(&queue),
            strs(&["a", "x", "y", "b", "c", "d", "e"])
        );
    }

    #[test]
    fn playing_through_added_songs_consumes_them() {
        let mut queue = start(album(), Some(0), "Album").add(strs(&["x", "y"]));
        queue = next(&queue);
        assert_eq!(current_item(&queue).as_deref(), Some("x"));
        assert_eq!(added_items(&queue), strs(&["y"]));
        queue = next(&next(&queue));
        assert_eq!(current_item(&queue).as_deref(), Some("b"));
        assert_eq!(flat_items(&queue), strs(&["a", "b", "c", "d", "e"]));
    }

    #[test]
    fn starting_a_new_source_keeps_the_added_songs() {
        let queue = start(album(), Some(0), "Album").add(strs(&["x"])).start(
            strs(&["p", "q"]),
            Some(0),
            Some("Playlist".into()),
            &mut rng(0),
        );
        assert_eq!(flat_items(&queue), strs(&["p", "x", "q"]));
        assert_eq!(queue.source_name.as_deref(), Some("Playlist"));
    }

    #[test]
    fn starting_a_new_source_while_an_added_song_plays_drops_that_song() {
        let queue = next(&start(album(), Some(0), "Album").add(strs(&["x", "y"]))).start(
            strs(&["p"]),
            Some(0),
            Some("Playlist".into()),
            &mut rng(0),
        );
        assert_eq!(flat_items(&queue), strs(&["p", "y"]));
    }

    #[test]
    fn going_back_from_an_added_song_queues_it_again() {
        let queue = previous(&next(
            &start(album(), Some(0), "Album").add(strs(&["x", "y"])),
        ));
        assert_eq!(current_item(&queue).as_deref(), Some("a"));
        assert_eq!(added_items(&queue), strs(&["x", "y"]));
        assert_eq!(
            flat_items(&queue),
            strs(&["a", "x", "y", "b", "c", "d", "e"])
        );
    }

    #[test]
    fn skipping_to_a_later_added_song_drops_the_ones_before_it() {
        let queue = start(album(), Some(0), "Album").add(strs(&["x", "y", "z"]));
        let skipped = queue.move_to(uid_of(&queue, "y"));
        assert_eq!(current_item(&skipped).as_deref(), Some("y"));
        assert_eq!(added_items(&skipped), strs(&["z"]));
    }

    #[test]
    fn skipping_to_an_upcoming_song_keeps_the_added_songs() {
        let queue = start(album(), Some(0), "Album").add(strs(&["x"]));
        let skipped = queue.move_to(uid_of(&queue, "d"));
        assert_eq!(flat_items(&skipped), strs(&["a", "b", "c", "d", "x", "e"]));
    }

    #[test]
    fn adding_to_an_empty_queue_makes_the_song_current() {
        let queue = PlayQueue::default().add(strs(&["x", "y"]));
        assert_eq!(current_item(&queue).as_deref(), Some("x"));
        assert_eq!(flat_items(&queue), strs(&["x", "y"]));
    }

    #[test]
    fn the_same_song_added_twice_is_two_entries() {
        let queue = start(album(), Some(0), "Album").add(strs(&["x", "x"]));
        let mut uids: Vec<i64> = queue.added.iter().map(|e| e.uid).collect();
        uids.dedup();
        assert_eq!(uids.len(), 2);
    }

    #[test]
    fn remove_drops_added_and_upcoming_songs_but_not_the_current_one() {
        let queue = start(album(), Some(1), "Album").add(strs(&["x"]));
        assert_eq!(
            flat_items(&queue.remove(uid_of(&queue, "x"))),
            strs(&["a", "b", "c", "d", "e"])
        );
        assert_eq!(
            flat_items(&queue.remove(uid_of(&queue, "d"))),
            strs(&["a", "b", "x", "c", "e"])
        );
        assert_eq!(queue, queue.remove(uid_of(&queue, "b")));
        assert_eq!(queue, queue.remove(uid_of(&queue, "a")));
    }

    #[test]
    fn move_reorders_added_and_upcoming_songs() {
        let queue = start(album(), Some(1), "Album").add(strs(&["x", "y"]));
        assert_eq!(
            flat_items(&queue.move_added(1, 0)),
            strs(&["a", "b", "y", "x", "c", "d", "e"])
        );
        assert_eq!(
            flat_items(&queue.move_upcoming(0, 2)),
            strs(&["a", "b", "x", "y", "d", "e", "c"])
        );
    }

    #[test]
    fn reordering_without_shuffle_survives_shuffle_on_and_off() {
        let queue = start(album(), Some(0), "Album").move_upcoming(3, 0);
        let round_trip = queue
            .set_shuffle(true, &mut rng(1))
            .set_shuffle(false, &mut rng(1));
        assert_eq!(flat_items(&round_trip), strs(&["a", "e", "b", "c", "d"]));
    }

    #[test]
    fn shuffle_on_keeps_the_current_song_and_shuffles_all_the_others_after_it() {
        let queue = start(album(), Some(2), "Album").set_shuffle(true, &mut rng(7));
        assert_eq!(current_item(&queue).as_deref(), Some("c"));
        assert_eq!(queue.current_index(), Some(0));
        let mut upcoming = items(queue.upcoming());
        upcoming.sort();
        assert_eq!(upcoming, strs(&["a", "b", "d", "e"]));
    }

    #[test]
    fn shuffle_off_returns_to_source_order_from_the_current_song() {
        let queue = next(&start(album(), Some(0), "Album").set_shuffle(true, &mut rng(3)));
        let current = current_item(&queue);
        let unshuffled = queue.set_shuffle(false, &mut rng(0));
        assert_eq!(current_item(&unshuffled), current);
        assert_eq!(flat_items(&unshuffled), album());
    }

    #[test]
    fn shuffle_leaves_added_songs_in_order() {
        let queue = start(album(), Some(0), "Album")
            .add(strs(&["x", "y"]))
            .set_shuffle(true, &mut rng(5));
        assert_eq!(flat_items(&queue)[1..3], strs(&["x", "y"])[..]);
    }

    #[test]
    fn starting_with_shuffle_on_picks_a_random_first_song() {
        let shuffled = PlayQueue::<String> {
            shuffle: true,
            ..Default::default()
        };
        let firsts: std::collections::HashSet<_> = (0..50)
            .map(|seed| {
                current_item(&shuffled.start(album(), None, Some("Album".into()), &mut rng(seed)))
            })
            .collect();
        assert!(firsts.len() > 1);
        let queue = shuffled.start(album(), None, Some("Album".into()), &mut rng(11));
        let mut all = flat_items(&queue);
        all.sort();
        assert_eq!(all, album());
        assert_eq!(queue.current_index(), Some(0));
    }

    #[test]
    fn starting_a_chosen_song_with_shuffle_on_plays_it_first() {
        let shuffled = PlayQueue::<String> {
            shuffle: true,
            ..Default::default()
        };
        let queue = shuffled.start(album(), Some(3), Some("Album".into()), &mut rng(2));
        assert_eq!(current_item(&queue).as_deref(), Some("d"));
        assert_eq!(queue.current_index(), Some(0));
    }

    #[test]
    fn shuffle_is_a_permutation() {
        let songs: Vec<String> = (1..=200).map(|i| i.to_string()).collect();
        let queue = start(songs.clone(), Some(0), "Songs").set_shuffle(true, &mut rng(42));
        let mut sorted = flat_items(&queue);
        sorted.sort();
        let mut expected = songs.clone();
        expected.sort();
        assert_eq!(sorted, expected);
        assert_ne!(flat_items(&queue), songs);
    }

    #[test]
    fn has_next_follows_the_repeat_mode() {
        let last = start(album(), Some(4), "Album");
        assert!(!last.has_next());
        assert!(last.set_repeat(RepeatMode::All).has_next());
        assert!(last.add(strs(&["x"])).has_next());
    }

    #[test]
    fn repeat_cycles_off_all_one() {
        assert_eq!(RepeatMode::Off.next(), RepeatMode::All);
        assert_eq!(RepeatMode::All.next(), RepeatMode::One);
        assert_eq!(RepeatMode::One.next(), RepeatMode::Off);
    }

    #[test]
    fn wrapping_around_with_repeat_all_restarts_the_source() {
        let queue = start(album(), Some(4), "Album").set_repeat(RepeatMode::All);
        let wrapped = queue.move_to(uid_of(&queue, "a"));
        assert_eq!(current_item(&wrapped).as_deref(), Some("a"));
        assert_eq!(flat_items(&wrapped), album());
    }

    #[test]
    fn filter_map_drops_missing_songs_and_keeps_the_current_one() {
        let queue = start(album(), Some(2), "Album").add(strs(&["x"]));
        let mapped = queue.filter_map(|item| (item != "b" && item != "d").then(|| item.clone()));
        assert_eq!(flat_items(&mapped), strs(&["a", "c", "x", "e"]));
        assert_eq!(current_item(&mapped).as_deref(), Some("c"));
    }

    #[test]
    fn when_the_current_song_is_dropped_the_next_one_takes_its_place() {
        let queue = start(album(), Some(2), "Album");
        let mapped = queue.filter_map(|item| (item != "c").then(|| item.clone()));
        assert_eq!(current_item(&mapped).as_deref(), Some("d"));
        let single = start(strs(&["a"]), Some(0), "Album");
        assert!(single.filter_map(|_| None::<String>).current().is_none());
    }

    #[test]
    fn filter_map_keeps_uids_so_the_saved_queue_matches_the_player() {
        let queue = start(album(), Some(0), "Album").add(strs(&["x"]));
        let uids: Vec<i64> = queue.flat().iter().map(|e| e.uid).collect();
        let mapped = queue.filter_map(|item| Some(item.to_uppercase()));
        let mapped_uids: Vec<i64> = mapped.flat().iter().map(|e| e.uid).collect();
        assert_eq!(uids, mapped_uids);
    }

    #[test]
    fn next_where_finds_the_first_match_after_the_current_song() {
        let queue = start(album(), Some(1), "Album").add(strs(&["x"]));
        assert_eq!(
            queue.next_where(|_| true).map(|e| e.item.as_str()),
            Some("x")
        );
        assert_eq!(
            queue
                .next_where(|i| i == "d" || i == "e")
                .map(|e| e.item.as_str()),
            Some("d")
        );
    }

    #[test]
    fn next_where_skips_the_current_song_and_does_not_wrap_without_repeat_all() {
        let queue = start(album(), Some(2), "Album");
        assert!(queue.next_where(|i| i == "a" || i == "c").is_none());
        assert!(
            queue
                .set_repeat(RepeatMode::One)
                .next_where(|i| i == "a")
                .is_none()
        );
    }

    #[test]
    fn next_where_wraps_around_with_repeat_all() {
        let queue = start(album(), Some(2), "Album").set_repeat(RepeatMode::All);
        assert_eq!(
            queue.next_where(|i| i == "b").map(|e| e.item.as_str()),
            Some("b")
        );
        assert!(queue.next_where(|i| i == "c").is_none());
    }

    #[test]
    fn json_round_trip() {
        let queue = start(album(), Some(1), "Album")
            .add(strs(&["x"]))
            .set_shuffle(true, &mut rng(9))
            .set_repeat(RepeatMode::All);
        let json = serde_json::to_string(&queue).unwrap();
        let restored: PlayQueue<String> = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, queue);
    }
}
