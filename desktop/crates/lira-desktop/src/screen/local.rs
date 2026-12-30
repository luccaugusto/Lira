//! The local library: albums, artists and songs of the local account, and the folders they come
//! from, where folders are added, removed and rescanned.
//!
//! The folder tree is built from the scanned files' paths, not read from disk.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use iced::widget::{Space, button, center, column, container, row, scrollable, text};
use iced::{Alignment, Element, Fill, Subscription, Task};
use lira_core::local::{LocalError, LocalFolder, ScanProgress};
use lira_core::model::{AccountId, SourcedTrack, TrackRef};
use lira_core::store::Store;

use crate::app::watch;
use crate::library::{LibraryList, count_label, library_changes, muted};
use crate::message::{Edit, Playback};
use crate::navigation::Page;
use crate::screen::{albums, artists, songs};
use crate::services::Services;
use crate::widget::track_row::SongStates;

const INDENT: f32 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Albums,
    Artists,
    Songs,
    Folders,
}

impl Tab {
    const ALL: [Tab; 4] = [Tab::Albums, Tab::Artists, Tab::Songs, Tab::Folders];

    fn label(self) -> &'static str {
        match self {
            Tab::Albums => "Albums",
            Tab::Artists => "Artists",
            Tab::Songs => "Songs",
            Tab::Folders => "Folders",
        }
    }
}

/// The directories of one root that hold songs, relative to it, each with the songs directly in
/// it, by path.
type Tree = Vec<(PathBuf, Vec<String>)>;

#[derive(Debug, Clone)]
pub enum Message {
    Tab(Tab),
    Albums(albums::Message),
    Artists(artists::Message),
    Songs(songs::Message),
    /// The library or the folders changed.
    Changed,
    /// The answer to the load numbered `.0`.
    Loaded(u64, Result<Vec<(LocalFolder, Tree)>, String>),
    Progress(Option<ScanProgress>),
    /// Turns the directory `.1` of the root `.0` open or closed.
    Toggle(i64, PathBuf),
    /// Plays, or with `add` queues, every song in the directory and below.
    PlayFolder {
        folder: i64,
        dir: PathBuf,
        add: bool,
    },
    AddFolder,
    /// The picked folder was added, or `None` when the picker was cancelled.
    FolderAdded(Result<Option<LocalFolder>, String>),
    Remove(i64),
    ConfirmRemove,
    CancelRemove,
    Removed(Result<(), String>),
    Rescan,
    Scanned(Result<(), String>),
    /// Reading a folder's songs failed.
    Failed(String),
    DismissNotice,
    /// A change to what plays; the app handles it.
    Playback(Playback),
}

impl Message {
    /// The page a row of the current tab asked for.
    pub fn opened(&self) -> Option<&Page> {
        use crate::library::Message as List;
        match self {
            Message::Albums(List::Open(page))
            | Message::Artists(List::Open(page))
            | Message::Songs(List::Open(page)) => Some(page),
            _ => None,
        }
    }

    pub fn playback(&self) -> Option<&Playback> {
        match self {
            Message::Songs(crate::library::Message::Playback(playback))
            | Message::Playback(playback) => Some(playback),
            _ => None,
        }
    }

    pub fn edit(&self) -> Option<&Edit> {
        match self {
            Message::Songs(crate::library::Message::Edit(edit)) => Some(edit),
            _ => None,
        }
    }
}

enum Body {
    Albums(albums::Screen),
    Artists(artists::Screen),
    Songs(songs::Screen),
    Folders,
}

pub struct LocalScreen {
    account: AccountId,
    key: u64,
    tab: Tab,
    body: Body,
    /// `None` until first loaded.
    folders: Option<Vec<(LocalFolder, Tree)>>,
    /// Numbers the latest load; answers to older ones are dropped.
    query: u64,
    /// Open directories, by root and path relative to it.
    open: HashSet<(i64, PathBuf)>,
    progress: Option<ScanProgress>,
    /// Files the last scan of each root couldn't read.
    unreadable: HashMap<i64, u32>,
    /// The root waiting for the user to confirm its removal.
    removing: Option<i64>,
    notice: Option<String>,
}

impl LocalScreen {
    pub fn new(account: AccountId, key: u64) -> Self {
        Self {
            account,
            key,
            tab: Tab::Albums,
            body: body(Tab::Albums, account, key),
            folders: None,
            query: 0,
            open: HashSet::new(),
            progress: None,
            unreadable: HashMap::new(),
            removing: None,
            notice: None,
        }
    }

    pub fn update(&mut self, message: Message, services: &Services) -> Task<Message> {
        match message {
            Message::Tab(tab) => {
                if tab != self.tab {
                    self.tab = tab;
                    self.body = body(tab, self.account, self.key);
                }
                Task::none()
            }
            Message::Albums(message) => match &mut self.body {
                Body::Albums(list) => list.update(message, services).map(Message::Albums),
                _ => Task::none(),
            },
            Message::Artists(message) => match &mut self.body {
                Body::Artists(list) => list.update(message, services).map(Message::Artists),
                _ => Task::none(),
            },
            Message::Songs(message) => match &mut self.body {
                Body::Songs(list) => list.update(message, services).map(Message::Songs),
                _ => Task::none(),
            },
            Message::Changed => self.reload(services),
            Message::Loaded(query, _) if query != self.query => Task::none(),
            Message::Loaded(_, Ok(folders)) => {
                self.folders = Some(folders);
                Task::none()
            }
            Message::Loaded(_, Err(error)) => {
                self.notice = Some(format!("Couldn't read the local folders: {error}"));
                Task::none()
            }
            Message::Progress(progress) => {
                if let Some(progress) = progress.as_ref().filter(|p| p.done) {
                    self.unreadable.insert(progress.folder, progress.unreadable);
                }
                self.progress = progress;
                Task::none()
            }
            Message::Toggle(folder, dir) => {
                let key = (folder, dir);
                if !self.open.remove(&key) {
                    self.open.insert(key);
                }
                Task::none()
            }
            Message::PlayFolder { folder, dir, add } => {
                let Some((root, tree)) = self.root(folder) else {
                    return Task::none();
                };
                let ids = songs_under(tree, &dir);
                let source = dir
                    .file_name()
                    .unwrap_or(root.path.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                let (store, account) = (services.store.clone(), self.account);
                Task::future(async move {
                    match folder_songs(&store, account, ids).await {
                        Ok(tracks) if tracks.is_empty() => None,
                        Ok(tracks) if add => Some(Message::Playback(Playback::AddToQueue(tracks))),
                        Ok(tracks) => Some(Message::Playback(Playback::Play {
                            tracks,
                            start: None,
                            source,
                        })),
                        Err(error) => Some(Message::Failed(error)),
                    }
                })
                .and_then(Task::done)
            }
            Message::AddFolder => {
                let local = services.local.clone();
                Task::future(async move {
                    let Some(picked) = rfd::AsyncFileDialog::new()
                        .set_title("Add a music folder")
                        .pick_folder()
                        .await
                    else {
                        return Message::FolderAdded(Ok(None));
                    };
                    let added = local.add_folder(picked.path().to_path_buf()).await;
                    Message::FolderAdded(added.map(Some).map_err(|error| match error {
                        LocalError::Nested => {
                            "That folder is inside, or holds, a folder already added.".to_string()
                        }
                        error => format!("Couldn't add the folder: {error}"),
                    }))
                })
            }
            Message::FolderAdded(Ok(None)) => Task::none(),
            Message::FolderAdded(Ok(Some(_))) => Task::batch([
                self.reload(services),
                self.update(Message::Rescan, services),
            ]),
            Message::FolderAdded(Err(error)) => {
                self.notice = Some(error);
                Task::none()
            }
            Message::Remove(folder) => {
                self.removing = Some(folder);
                Task::none()
            }
            Message::CancelRemove => {
                self.removing = None;
                Task::none()
            }
            Message::ConfirmRemove => {
                let Some(folder) = self.removing.take() else {
                    return Task::none();
                };
                self.unreadable.remove(&folder);
                let local = services.local.clone();
                Task::future(async move {
                    let removed = local.remove_folder(folder).await;
                    Message::Removed(removed.map_err(|error| error.to_string()))
                })
            }
            Message::Removed(result) => {
                if let Err(error) = result {
                    self.notice = Some(format!("Couldn't remove the folder: {error}"));
                }
                self.reload(services)
            }
            Message::Rescan => {
                let local = services.local.clone();
                Task::future(async move {
                    let scanned = local.scan().await;
                    Message::Scanned(scanned.map_err(|error| error.to_string()))
                })
            }
            Message::Scanned(Ok(())) => Task::none(),
            Message::Scanned(Err(error)) => {
                self.notice = Some(format!("Couldn't scan the local folders: {error}"));
                Task::none()
            }
            Message::Failed(error) => {
                self.notice = Some(format!("Couldn't read the folder's songs: {error}"));
                Task::none()
            }
            Message::DismissNotice => {
                self.notice = None;
                Task::none()
            }
            Message::Playback(_) => Task::none(),
        }
    }

    fn reload(&mut self, services: &Services) -> Task<Message> {
        self.query += 1;
        let query = self.query;
        let local = services.local.clone();
        Task::future(async move {
            let loaded = async {
                let mut folders = Vec::new();
                for folder in local.folders().await? {
                    let tree = local.tree(folder.id).await?;
                    folders.push((folder, tree));
                }
                Ok::<_, lira_core::store::StoreError>(folders)
            };
            Message::Loaded(query, loaded.await.map_err(|error| error.to_string()))
        })
    }

    fn root(&self, folder: i64) -> Option<(&LocalFolder, &Tree)> {
        self.folders
            .iter()
            .flatten()
            .find(|(root, _)| root.id == folder)
            .map(|(root, tree)| (root, tree))
    }

    pub fn view<'a>(&'a self, states: &'a SongStates) -> Element<'a, Message> {
        let mut layout = column![];
        if let Some(notice) = &self.notice {
            layout = layout.push(
                container(
                    row![
                        text(notice).style(text::danger).width(Fill),
                        button(text("Dismiss"))
                            .style(button::text)
                            .on_press(Message::DismissNotice),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([4, 12]),
            );
        }
        if self.folders.as_ref().is_some_and(Vec::is_empty) {
            return layout
                .push(center(
                    column![
                        text("No local folders yet."),
                        button(text("Add folder")).on_press(Message::AddFolder),
                    ]
                    .spacing(12)
                    .align_x(Alignment::Center),
                ))
                .into();
        }

        let mut tabs = row(Tab::ALL.iter().map(|&tab| {
            let style = if tab == self.tab {
                button::primary
            } else {
                button::secondary
            };
            button(text(tab.label()))
                .style(style)
                .on_press(Message::Tab(tab))
                .into()
        }))
        .spacing(8)
        .padding(12);
        if self.tab == Tab::Folders {
            tabs = tabs
                .push(Space::new().width(Fill))
                .push(
                    button(text("Rescan"))
                        .style(button::secondary)
                        .on_press_maybe(self.scanning().is_none().then_some(Message::Rescan)),
                )
                .push(button(text("Add folder")).on_press(Message::AddFolder));
        }
        let content = match &self.body {
            Body::Albums(list) => list.view(states).map(Message::Albums),
            Body::Artists(list) => list.view(states).map(Message::Artists),
            Body::Songs(list) => list.view(states).map(Message::Songs),
            Body::Folders => self.folders_view(),
        };
        layout.push(tabs).push(content).into()
    }

    /// The root being scanned and how far it got.
    fn scanning(&self) -> Option<&ScanProgress> {
        self.progress.as_ref().filter(|progress| !progress.done)
    }

    fn status(&self) -> Option<String> {
        if let Some(progress) = self.scanning() {
            let path = self
                .root(progress.folder)
                .map(|(root, _)| root.path.display().to_string())
                .unwrap_or_default();
            return Some(format!(
                "Scanning {path}: {}",
                count_label(progress.seen.into(), "file", "files")
            ));
        }
        let unreadable: u32 = self.unreadable.values().sum();
        (unreadable > 0).then(|| match unreadable {
            1 => "1 file could not be read".to_string(),
            n => format!("{n} files could not be read"),
        })
    }

    fn folders_view(&self) -> Element<'_, Message> {
        let mut list = column![].spacing(2).padding([0, 12]);
        if let Some(status) = self.status() {
            list = list.push(text(status).size(13).style(muted));
        }
        for (root, tree) in self.folders.iter().flatten() {
            list = list.push(self.root_row(root, tree));
            if self.removing == Some(root.id) {
                list = list.push(confirm_removal(root));
            }
            if self.open.contains(&(root.id, PathBuf::new())) {
                list = self.push_subfolders(list, root.id, tree, Path::new(""), 1);
            }
        }
        scrollable(list).width(Fill).height(Fill).into()
    }

    fn push_subfolders<'a>(
        &self,
        mut list: iced::widget::Column<'a, Message>,
        folder: i64,
        tree: &Tree,
        dir: &Path,
        depth: u16,
    ) -> iced::widget::Column<'a, Message> {
        for sub in subfolders(tree, dir) {
            let name = sub
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let open = self.open.contains(&(folder, sub.clone()));
            let expandable = !subfolders(tree, &sub).is_empty();
            list = list.push(folder_row(
                folder,
                sub.clone(),
                name,
                None,
                depth,
                expandable.then_some(open),
                true,
            ));
            if open {
                list = self.push_subfolders(list, folder, tree, &sub, depth + 1);
            }
        }
        list
    }

    fn root_row<'a>(&self, root: &'a LocalFolder, tree: &Tree) -> Element<'a, Message> {
        let open = self.open.contains(&(root.id, PathBuf::new()));
        let expandable = !subfolders(tree, Path::new("")).is_empty();
        let note = match (root.available, self.unreadable.get(&root.id)) {
            (false, _) => Some("unavailable".to_string()),
            (true, Some(&n)) if n > 0 => Some(format!("{n} unreadable")),
            _ => None,
        };
        row![
            folder_row(
                root.id,
                PathBuf::new(),
                root.path.display().to_string(),
                note,
                0,
                expandable.then_some(open),
                !tree.is_empty(),
            ),
            button(text("Remove"))
                .style(button::text)
                .on_press(Message::Remove(root.id)),
        ]
        .align_y(Alignment::Center)
        .into()
    }

    pub fn restore_scroll<M: Send + 'static>(&self) -> Task<M> {
        match &self.body {
            Body::Albums(list) => list.restore_scroll(),
            Body::Artists(list) => list.restore_scroll(),
            Body::Songs(list) => list.restore_scroll(),
            Body::Folders => Task::none(),
        }
    }

    pub fn subscription(&self, services: &Services) -> Subscription<Message> {
        let list = match &self.body {
            Body::Albums(list) => list.subscription(services).map(Message::Albums),
            Body::Artists(list) => list.subscription(services).map(Message::Artists),
            Body::Songs(list) => list.subscription(services).map(Message::Songs),
            Body::Folders => Subscription::none(),
        };
        let folders = library_changes(("local-folders", self.account, self.key), &services.store)
            .map(|_| Message::Changed);
        let progress =
            watch(("local-scan", self.key), services.local.progress()).map(Message::Progress);
        Subscription::batch([list, folders, progress])
    }
}

/// Each tab's list gets its own subscription key, so switching back to a tab loads it afresh.
fn body(tab: Tab, account: AccountId, key: u64) -> Body {
    let key = key << 2 | tab as u64;
    match tab {
        Tab::Albums => {
            Body::Albums(LibraryList::new(albums::Albums::default(), account, key).local())
        }
        Tab::Artists => {
            Body::Artists(LibraryList::new(artists::Artists::default(), account, key).local())
        }
        Tab::Songs => Body::Songs(LibraryList::new(songs::Songs::default(), account, key).local()),
        Tab::Folders => Body::Folders,
    }
}

/// One directory: an open toggle when `open` is known, its name, and Play and Add to queue when
/// it has songs.
fn folder_row<'a>(
    folder: i64,
    dir: PathBuf,
    name: String,
    note: Option<String>,
    depth: u16,
    open: Option<bool>,
    has_songs: bool,
) -> Element<'a, Message> {
    let toggle: Element<'a, Message> = match open {
        Some(open) => button(text(if open { "▾" } else { "▸" }))
            .padding([0, 4])
            .style(button::text)
            .on_press(Message::Toggle(folder, dir.clone()))
            .into(),
        None => Space::new().width(22).into(),
    };
    let mut names = row![text(name).wrapping(text::Wrapping::None)].spacing(8);
    if let Some(note) = note {
        names = names.push(text(note).size(13).style(muted));
    }
    let play = |add: bool| Message::PlayFolder {
        folder,
        dir: dir.clone(),
        add,
    };
    row![
        Space::new().width(INDENT * f32::from(depth)),
        toggle,
        container(names).width(Fill).clip(true),
        button(text("Play"))
            .style(button::text)
            .on_press_maybe(has_songs.then(|| play(false))),
        button(text("Add to queue"))
            .style(button::text)
            .on_press_maybe(has_songs.then(|| play(true))),
    ]
    .spacing(4)
    .height(36)
    .align_y(Alignment::Center)
    .into()
}

fn confirm_removal(root: &LocalFolder) -> Element<'_, Message> {
    container(
        row![
            text(format!(
                "Remove {}? Its songs leave the library; playlists keep them as unavailable.",
                root.path.display()
            ))
            .width(Fill),
            button(text("Remove"))
                .style(button::danger)
                .on_press(Message::ConfirmRemove),
            button(text("Cancel"))
                .style(button::secondary)
                .on_press(Message::CancelRemove),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding(8)
    .style(container::bordered_box)
    .into()
}

/// The directories directly inside `dir` that hold songs, or have some below them.
fn subfolders(tree: &Tree, dir: &Path) -> Vec<PathBuf> {
    let children: BTreeSet<PathBuf> = tree
        .iter()
        .filter_map(|(path, _)| path.strip_prefix(dir).ok())
        .filter_map(|rest| rest.components().next())
        .map(|first| dir.join(first))
        .collect();
    children.into_iter().collect()
}

/// Every song in `dir` and below, directory by directory in path order.
fn songs_under(tree: &Tree, dir: &Path) -> Vec<String> {
    tree.iter()
        .filter(|(path, _)| path.starts_with(dir))
        .flat_map(|(_, ids)| ids.iter().cloned())
        .collect()
}

/// The local songs `ids`, in that order; ids whose song is gone are left out.
async fn folder_songs(
    store: &Store,
    account: AccountId,
    ids: Vec<String>,
) -> Result<Vec<SourcedTrack>, String> {
    let refs: Vec<TrackRef> = ids.into_iter().map(|id| TrackRef { account, id }).collect();
    let mut found = store
        .sourced_tracks(&refs)
        .await
        .map_err(|error| error.to_string())?;
    Ok(refs
        .iter()
        .filter_map(|r| {
            found
                .remove(r)
                .map(|track| SourcedTrack::new(account, track))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::test_store;
    use crate::screen::songs::test_track;

    fn tree() -> Tree {
        vec![
            (PathBuf::new(), vec!["loose".into()]),
            (
                PathBuf::from("Artist/Album 1"),
                vec!["a1".into(), "a2".into()],
            ),
            (PathBuf::from("Artist/Album 2"), vec!["b1".into()]),
            (PathBuf::from("Other"), vec!["o1".into()]),
        ]
    }

    #[test]
    fn subfolders_include_directories_with_songs_only_below_them() {
        assert_eq!(
            subfolders(&tree(), Path::new("")),
            [PathBuf::from("Artist"), PathBuf::from("Other")]
        );
        assert_eq!(
            subfolders(&tree(), Path::new("Artist")),
            [
                PathBuf::from("Artist/Album 1"),
                PathBuf::from("Artist/Album 2")
            ]
        );
        assert!(subfolders(&tree(), Path::new("Other")).is_empty());
    }

    #[test]
    fn a_folder_plays_its_songs_and_those_below_it_in_path_order() {
        assert_eq!(
            songs_under(&tree(), Path::new("Artist")),
            ["a1", "a2", "b1"]
        );
        assert_eq!(
            songs_under(&tree(), Path::new("")),
            ["loose", "a1", "a2", "b1", "o1"]
        );
        assert!(songs_under(&tree(), Path::new("Art")).is_empty());
    }

    #[tokio::test]
    async fn folder_songs_keep_their_order_and_skip_gone_ones() {
        let (store, _) = test_store().await;
        let local = store.local_account().await.unwrap();
        store
            .upsert_tracks(
                local,
                vec![test_track("t1", "One"), test_track("t2", "Two")],
            )
            .await
            .unwrap();

        let songs = folder_songs(&store, local, vec!["t2".into(), "gone".into(), "t1".into()])
            .await
            .unwrap();

        let ids: Vec<_> = songs.iter().map(|s| s.track.id.as_str()).collect();
        assert_eq!(ids, ["t2", "t1"]);
        assert!(songs.iter().all(|s| s.account == local));
    }

    #[test]
    fn rows_of_each_tab_ask_the_app_for_pages_and_playback() {
        use crate::library::Message as List;
        let open = Message::Albums(List::Open(Page::Album("a1".into())));
        assert_eq!(open.opened(), Some(&Page::Album("a1".into())));
        let play = Message::Playback(Playback::Next);
        assert_eq!(play.playback(), Some(&Playback::Next));
        assert!(Message::Changed.opened().is_none());
    }
}
