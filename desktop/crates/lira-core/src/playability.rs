use std::collections::HashSet;

use crate::model::Track;

/// Which songs can be played right now: downloaded ones always, the others only while online.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Playability {
    /// `None` while online, when every song can play; otherwise the ids of the downloaded songs.
    offline_playable: Option<HashSet<String>>,
}

impl Playability {
    pub fn new(online: bool, downloaded: impl IntoIterator<Item = String>) -> Self {
        Self {
            offline_playable: (!online).then(|| downloaded.into_iter().collect()),
        }
    }

    pub fn is_playable(&self, track_id: &str) -> bool {
        self.offline_playable
            .as_ref()
            .is_none_or(|ids| ids.contains(track_id))
    }

    /// The songs of `tracks` that can play, with `start_index` moved to match; `None` when the chosen song can't.
    pub fn playable_only(
        &self,
        tracks: Vec<Track>,
        start_index: Option<usize>,
    ) -> Option<(Vec<Track>, Option<usize>)> {
        playable_slice(tracks, start_index, |t| self.is_playable(&t.id))
    }
}

/// `items` without the ones `playable` rejects, and the position of `start_index`'s item among the rest.
/// `None` when `start_index`'s item is rejected or nothing is left.
pub fn playable_slice<T>(
    items: Vec<T>,
    start_index: Option<usize>,
    playable: impl Fn(&T) -> bool,
) -> Option<(Vec<T>, Option<usize>)> {
    if let Some(start) = start_index
        && !items.get(start).is_some_and(&playable)
    {
        return None;
    }
    let mut kept = Vec::with_capacity(items.len());
    let mut new_index = None;
    for (index, item) in items.into_iter().enumerate() {
        if playable(&item) {
            if Some(index) == start_index {
                new_index = Some(kept.len());
            }
            kept.push(item);
        }
    }
    (!kept.is_empty()).then_some((kept, new_index))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn songs() -> Vec<&'static str> {
        vec!["a", "b", "c", "d"]
    }

    fn downloaded(song: &&str) -> bool {
        ["b", "d"].contains(song)
    }

    #[test]
    fn keeps_only_playable_songs_and_follows_the_chosen_one() {
        assert_eq!(
            playable_slice(songs(), Some(3), downloaded),
            Some((vec!["b", "d"], Some(1)))
        );
    }

    #[test]
    fn without_a_chosen_song_keeps_the_playable_ones() {
        assert_eq!(
            playable_slice(songs(), None, downloaded),
            Some((vec!["b", "d"], None))
        );
    }

    #[test]
    fn an_unplayable_chosen_song_plays_nothing() {
        assert_eq!(playable_slice(songs(), Some(2), downloaded), None);
    }

    #[test]
    fn nothing_playable_plays_nothing() {
        assert_eq!(playable_slice(songs(), None, |_| false), None);
    }

    #[test]
    fn offline_only_downloaded_songs_play() {
        let offline = Playability::new(false, ["b".to_string()]);
        assert!(offline.is_playable("b"));
        assert!(!offline.is_playable("a"));
        assert!(Playability::new(true, []).is_playable("a"));
    }
}
