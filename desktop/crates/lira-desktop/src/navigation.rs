//! Where the user is: a stack of pages with the section's list at the bottom.

use lira_core::model::AccountId;

/// A page that opens from a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    Album(String),
    Artist(String),
    /// `name` is shown while the page loads.
    Playlist {
        id: String,
        name: String,
    },
    /// The page of `account`, from a row of a list that mixes accounts; any other page shows
    /// the account of the entry it opens from.
    Of(AccountId, Box<Page>),
}

impl Page {
    pub fn of(account: AccountId, page: Page) -> Self {
        Page::Of(account, Box::new(page))
    }

    /// The page to open and its account, `opener` unless the page names one.
    pub fn resolve(self, opener: AccountId) -> (Page, AccountId) {
        match self {
            Page::Of(account, page) => page.resolve(account),
            page => (page, opener),
        }
    }
}

/// A stack that always holds its root.
#[derive(Debug)]
pub struct Navigation<T> {
    stack: Vec<T>,
}

impl<T> Navigation<T> {
    pub fn new(root: T) -> Self {
        Self { stack: vec![root] }
    }

    pub fn current(&self) -> &T {
        self.stack.last().expect("the stack holds its root")
    }

    pub fn push(&mut self, entry: T) {
        self.stack.push(entry);
    }

    /// Leaves the current page; the root stays.
    pub fn back(&mut self) -> bool {
        let can = self.can_go_back();
        if can {
            self.stack.pop();
        }
        can
    }

    pub fn can_go_back(&self) -> bool {
        self.stack.len() > 1
    }

    /// Drops every page and makes `root` the only entry.
    pub fn reset(&mut self, root: T) {
        self.stack.clear();
        self.stack.push(root);
    }

    /// Leaves pages down to and including the topmost entry that `matches`; the root stays.
    pub fn back_past(&mut self, matches: impl Fn(&T) -> bool) {
        if let Some(index) = self.stack.iter().rposition(matches) {
            self.stack.truncate(index.max(1));
        }
    }

    pub fn any(&self, matches: impl Fn(&T) -> bool) -> bool {
        self.stack.iter().any(matches)
    }

    pub fn get_mut(&mut self, matches: impl Fn(&T) -> bool) -> Option<&mut T> {
        self.stack.iter_mut().find(|entry| matches(entry))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_of_an_account_opens_with_it() {
        let album = Page::Album("a1".into());
        assert_eq!(album.clone().resolve(1), (album.clone(), 1));
        assert_eq!(Page::of(2, album.clone()).resolve(1), (album, 2));
    }

    #[test]
    fn back_stops_at_the_root() {
        let mut nav = Navigation::new("albums");
        assert!(!nav.can_go_back());
        assert!(!nav.back());
        nav.push("album 1");
        nav.push("artist 2");
        assert_eq!(*nav.current(), "artist 2");
        assert!(nav.back());
        assert_eq!(*nav.current(), "album 1");
        assert!(nav.back());
        assert!(!nav.back());
        assert_eq!(*nav.current(), "albums");
    }

    #[test]
    fn reset_drops_every_page() {
        let mut nav = Navigation::new("albums");
        nav.push("album 1");
        nav.reset("songs");
        assert_eq!(*nav.current(), "songs");
        assert!(!nav.can_go_back());
    }

    #[test]
    fn back_past_leaves_the_matching_entry_and_the_pages_above_it() {
        let mut nav = Navigation::new("albums");
        nav.push("search");
        nav.push("album 1");
        nav.push("artist 2");
        nav.back_past(|entry| *entry == "search");
        assert_eq!(*nav.current(), "albums");
        assert!(!nav.can_go_back());

        nav.back_past(|entry| *entry == "search");
        nav.back_past(|entry| *entry == "albums");
        assert_eq!(*nav.current(), "albums");
    }

    #[test]
    fn entries_below_the_current_page_stay_reachable() {
        let mut nav = Navigation::new(1);
        nav.push(2);
        nav.push(3);
        *nav.get_mut(|entry| *entry == 2).unwrap() = 20;
        nav.back();
        assert_eq!(*nav.current(), 20);
        assert!(nav.get_mut(|entry| *entry == 3).is_none());
    }
}
