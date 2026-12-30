use std::collections::HashSet;

use tokio::sync::watch;

use crate::model::{Account, AccountId};

/// Which songs can be played right now. Local songs always can. Songs of the signed-in account can while online,
/// and when downloaded; songs of any other account can't.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Playability {
    signed_in: Option<AccountId>,
    local: AccountId,
    /// `None` while online, when every song of the signed-in account can play; otherwise the ids of its downloaded
    /// songs.
    offline_playable: Option<HashSet<String>>,
}

impl Playability {
    pub fn new(
        online: bool,
        signed_in: Option<AccountId>,
        local: AccountId,
        downloaded: impl IntoIterator<Item = String>,
    ) -> Self {
        Self {
            signed_in,
            local,
            offline_playable: (!online).then(|| downloaded.into_iter().collect()),
        }
    }

    pub fn is_offline(&self) -> bool {
        self.offline_playable.is_some()
    }

    /// Whether songs of `account` can play at all: it is the local account or the signed-in one.
    pub fn is_available(&self, account: AccountId) -> bool {
        account == self.local || Some(account) == self.signed_in
    }

    pub fn is_local(&self, account: AccountId) -> bool {
        account == self.local
    }

    pub fn is_playable(&self, account: AccountId, track_id: &str) -> bool {
        if account == self.local {
            return true;
        }
        Some(account) == self.signed_in
            && self
                .offline_playable
                .as_ref()
                .is_none_or(|ids| ids.contains(track_id))
    }
}

/// Follows whether the app is online, which songs are downloaded and who is signed in. Must be called within a
/// tokio runtime; the task ends once nothing watches the result.
pub fn follow(
    mut online: watch::Receiver<bool>,
    mut downloaded: watch::Receiver<HashSet<String>>,
    mut signed_in: watch::Receiver<Option<Account>>,
    local: AccountId,
) -> watch::Receiver<Playability> {
    let current = move |online: &mut watch::Receiver<bool>,
                        downloaded: &mut watch::Receiver<HashSet<String>>,
                        signed_in: &mut watch::Receiver<Option<Account>>| {
        let online = *online.borrow_and_update();
        let account = signed_in.borrow_and_update().as_ref().map(|a| a.id);
        Playability::new(
            online,
            account,
            local,
            downloaded.borrow_and_update().iter().cloned(),
        )
    };

    let (tx, rx) = watch::channel(current(&mut online, &mut downloaded, &mut signed_in));
    tokio::spawn(async move {
        let (mut online_open, mut downloaded_open, mut signed_in_open) = (true, true, true);
        loop {
            tokio::select! {
                changed = online.changed(), if online_open => online_open = changed.is_ok(),
                changed = downloaded.changed(), if downloaded_open => {
                    downloaded_open = changed.is_ok();
                }
                changed = signed_in.changed(), if signed_in_open => {
                    signed_in_open = changed.is_ok();
                }
                () = tx.closed() => return,
            }
            let next = current(&mut online, &mut downloaded, &mut signed_in);
            tx.send_if_modified(|playability| {
                let changed = *playability != next;
                if changed {
                    *playability = next;
                }
                changed
            });
        }
    });
    rx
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

    const SIGNED_IN: AccountId = 1;
    const OTHER: AccountId = 2;
    const LOCAL: AccountId = 3;

    fn playability(online: bool, downloaded: &[&str]) -> Playability {
        Playability::new(
            online,
            Some(SIGNED_IN),
            LOCAL,
            downloaded.iter().map(|s| s.to_string()),
        )
    }

    #[test]
    fn songs_of_the_signed_in_account_play_online_or_downloaded() {
        let online = playability(true, &["b"]);
        assert!(online.is_playable(SIGNED_IN, "a"));
        assert!(online.is_playable(SIGNED_IN, "b"));
        assert!(!online.is_offline());

        let offline = playability(false, &["b"]);
        assert!(!offline.is_playable(SIGNED_IN, "a"));
        assert!(offline.is_playable(SIGNED_IN, "b"));
        assert!(offline.is_offline());
    }

    #[test]
    fn local_songs_always_play() {
        assert!(playability(true, &[]).is_playable(LOCAL, "a"));
        assert!(playability(false, &[]).is_playable(LOCAL, "a"));
        assert!(Playability::new(false, None, LOCAL, []).is_playable(LOCAL, "a"));
    }

    #[test]
    fn songs_of_another_account_never_play() {
        assert!(!playability(true, &["a"]).is_playable(OTHER, "a"));
        assert!(!Playability::new(true, None, LOCAL, []).is_playable(SIGNED_IN, "a"));
        assert!(!playability(true, &[]).is_available(OTHER));
        assert!(playability(true, &[]).is_available(LOCAL));
    }

    fn account(id: AccountId) -> Account {
        Account {
            id,
            kind: crate::model::AccountKind::Jellyfin,
            server_id: String::new(),
            server_url: String::new(),
            server_name: String::new(),
            user_id: String::new(),
            user_name: String::new(),
        }
    }

    #[tokio::test]
    async fn follows_going_offline_new_downloads_and_sign_out() {
        let online = watch::channel(true).0;
        let downloaded = watch::channel(HashSet::from(["b".to_string()])).0;
        let signed_in = watch::channel(Some(account(SIGNED_IN))).0;
        let mut playability = follow(
            online.subscribe(),
            downloaded.subscribe(),
            signed_in.subscribe(),
            LOCAL,
        );
        assert!(playability.borrow_and_update().is_playable(SIGNED_IN, "a"));

        online.send_replace(false);
        let offline = playability
            .wait_for(|p| p.is_offline())
            .await
            .unwrap()
            .clone();
        assert!(offline.is_playable(SIGNED_IN, "b"));
        assert!(!offline.is_playable(SIGNED_IN, "a"));

        downloaded.send_modify(|ids| {
            ids.insert("a".to_string());
        });
        playability
            .wait_for(|p| p.is_playable(SIGNED_IN, "a"))
            .await
            .unwrap();

        signed_in.send_replace(None);
        playability
            .wait_for(|p| !p.is_playable(SIGNED_IN, "a"))
            .await
            .unwrap();
    }
}
