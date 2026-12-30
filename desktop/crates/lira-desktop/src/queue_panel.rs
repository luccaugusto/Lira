//! The queue beside the content: "Now playing", "Next in queue" and "Next from: <source>",
//! with a row selected for the keyboard (Delete, Alt+Up, Alt+Down), and "Save as playlist".

use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Fill};
use lira_core::model::{AccountId, SourcedTrack};
use lira_core::playback::PlaybackState;
use lira_core::queue::{PlayQueue, QueueEntry};

use crate::library::muted;
use crate::message::Playback;

pub const WIDTH: f32 = 340.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message {
    Select(i64),
    Play(i64),
    MoveUp(i64),
    MoveDown(i64),
    Remove(i64),
    RemoveSelected,
    MoveSelectedUp,
    MoveSelectedDown,
    /// Handled by the app, with [`shown_track_ids`].
    SaveAsPlaylist,
}

#[derive(Debug, Default)]
pub struct QueuePanel {
    selected: Option<i64>,
}

/// Where an entry sits in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Current,
    /// Index in "Next in queue", and how many songs it has.
    Added(usize, usize),
    /// Index in "Next from", and how many songs it has.
    Upcoming(usize, usize),
}

/// The songs the panel lists, in its order: what plays now, then what plays next.
fn shown(queue: &PlayQueue<SourcedTrack>) -> impl Iterator<Item = &SourcedTrack> {
    queue
        .current()
        .into_iter()
        .chain(queue.added.iter())
        .chain(queue.upcoming())
        .map(|entry| &entry.item)
}

pub fn shown_track_ids(queue: &PlayQueue<SourcedTrack>) -> Vec<String> {
    shown(queue).map(|item| item.track.id.clone()).collect()
}

/// Whether the panel lists a song of the `local` account, which a Jellyfin playlist can't hold.
pub fn shows_local(queue: &PlayQueue<SourcedTrack>, local: AccountId) -> bool {
    shown(queue).any(|item| item.account == local)
}

fn place(queue: &PlayQueue<SourcedTrack>, uid: i64) -> Option<Place> {
    if queue.current().is_some_and(|e| e.uid == uid) {
        return Some(Place::Current);
    }
    if let Some(index) = queue.added.iter().position(|e| e.uid == uid) {
        return Some(Place::Added(index, queue.added.len()));
    }
    let upcoming = queue.upcoming();
    upcoming
        .iter()
        .position(|e| e.uid == uid)
        .map(|index| Place::Upcoming(index, upcoming.len()))
}

/// The change that moves `uid` one row up or down within its section.
fn moved(queue: &PlayQueue<SourcedTrack>, uid: i64, up: bool) -> Option<Playback> {
    let step = |index: usize, len: usize| {
        let to = if up { index.checked_sub(1)? } else { index + 1 };
        (to < len).then_some((index, to))
    };
    match place(queue, uid)? {
        Place::Current => None,
        Place::Added(index, len) => {
            step(index, len).map(|(from, to)| Playback::MoveAdded { from, to })
        }
        Place::Upcoming(index, len) => {
            step(index, len).map(|(from, to)| Playback::MoveUpcoming { from, to })
        }
    }
}

impl QueuePanel {
    /// Handles a message about `queue`; returns the change to what plays it asks for.
    pub fn update(
        &mut self,
        message: Message,
        queue: &PlayQueue<SourcedTrack>,
    ) -> Option<Playback> {
        match message {
            Message::Select(uid) => {
                self.selected = Some(uid);
                None
            }
            Message::Play(uid) => Some(Playback::SkipTo(uid)),
            Message::MoveUp(uid) => moved(queue, uid, true),
            Message::MoveDown(uid) => moved(queue, uid, false),
            Message::Remove(uid) => self.remove(queue, uid),
            Message::RemoveSelected => self.remove(queue, self.selected?),
            Message::MoveSelectedUp => moved(queue, self.selected?, true),
            Message::MoveSelectedDown => moved(queue, self.selected?, false),
            Message::SaveAsPlaylist => None,
        }
    }

    /// Removes an added or upcoming song; the selection moves to the row that takes its place.
    fn remove(&mut self, queue: &PlayQueue<SourcedTrack>, uid: i64) -> Option<Playback> {
        if matches!(place(queue, uid)?, Place::Current) {
            return None;
        }
        if self.selected == Some(uid) {
            let rows: Vec<i64> = queue
                .added
                .iter()
                .chain(queue.upcoming())
                .map(|e| e.uid)
                .collect();
            let index = rows.iter().position(|&row| row == uid);
            self.selected = index.and_then(|i| {
                rows.get(i + 1)
                    .or(i.checked_sub(1).and_then(|i| rows.get(i)))
                    .copied()
            });
        }
        Some(Playback::Remove(uid))
    }

    /// "Save as playlist" is disabled when not `savable`.
    pub fn view<'a>(&'a self, state: &'a PlaybackState, savable: bool) -> Element<'a, Message> {
        let queue = &state.queue;
        let Some(current) = queue.current() else {
            return container(text("Nothing is playing.").style(muted))
                .center(Fill)
                .width(WIDTH)
                .into();
        };
        let save = button(text("Save as playlist").size(13))
            .style(button::secondary)
            .on_press_maybe(savable.then_some(Message::SaveAsPlaylist));
        let mut content = column![
            container(save).width(Fill).align_right(Fill),
            heading("Now playing"),
            self.row(current, Place::Current)
        ]
        .spacing(2)
        .padding(8);
        if !queue.added.is_empty() {
            content = content.push(heading("Next in queue"));
            let len = queue.added.len();
            for (index, entry) in queue.added.iter().enumerate() {
                content = content.push(self.row(entry, Place::Added(index, len)));
            }
        }
        let upcoming = queue.upcoming();
        if !upcoming.is_empty() {
            let source = queue.source_name.as_deref().unwrap_or_default();
            content = content.push(heading(format!("Next from: {source}")));
            let len = upcoming.len();
            for (index, entry) in upcoming.into_iter().enumerate() {
                content = content.push(self.row(entry, Place::Upcoming(index, len)));
            }
        }
        container(scrollable(content).height(Fill))
            .width(WIDTH)
            .height(Fill)
            .into()
    }

    fn row<'a>(&self, entry: &'a QueueEntry<SourcedTrack>, place: Place) -> Element<'a, Message> {
        let uid = entry.uid;
        let names = column![
            text(&entry.item.track.name)
                .size(14)
                .wrapping(text::Wrapping::None),
            text(&entry.item.track.artist_names)
                .size(12)
                .wrapping(text::Wrapping::None)
                .style(muted),
        ]
        .spacing(2);
        let action = |label: &'a str, message: Option<Message>| {
            button(text(label).size(13))
                .padding([2, 6])
                .style(button::text)
                .on_press_maybe(message)
        };
        let mut actions = row![action("▶", Some(Message::Play(uid)))].align_y(Alignment::Center);
        if let Place::Added(index, len) | Place::Upcoming(index, len) = place {
            actions = actions
                .push(action("↑", (index > 0).then_some(Message::MoveUp(uid))))
                .push(action(
                    "↓",
                    (index + 1 < len).then_some(Message::MoveDown(uid)),
                ))
                .push(action("✕", Some(Message::Remove(uid))));
        }
        let selected = self.selected == Some(uid);
        button(
            row![container(names).width(Fill).clip(true), actions]
                .spacing(4)
                .align_y(Alignment::Center),
        )
        .width(Fill)
        .padding([4, 8])
        .style(if selected {
            button::secondary
        } else {
            button::text
        })
        .on_press(Message::Select(uid))
        .into()
    }
}

fn heading<'a>(title: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    text(title).size(13).style(muted).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::songs::test_track;

    /// Plays s0 of s0..s3, with x0 and x1 added: "Next in queue" is x0, x1 and "Next from" s1..s3.
    fn queue() -> PlayQueue<SourcedTrack> {
        let source: Vec<_> = ["s0", "s1", "s2", "s3"]
            .into_iter()
            .enumerate()
            .map(|(uid, id)| QueueEntry {
                uid: uid as i64,
                item: SourcedTrack::new(1, test_track(id, id)),
            })
            .collect();
        PlayQueue {
            source_name: Some("Album".into()),
            order: (0..source.len()).collect(),
            next_uid: source.len() as i64,
            source,
            ..PlayQueue::default()
        }
        .add(SourcedTrack::all(
            1,
            [test_track("x0", "x0"), test_track("x1", "x1")],
        ))
    }

    fn uid(queue: &PlayQueue<SourcedTrack>, id: &str) -> i64 {
        queue
            .flat()
            .iter()
            .find(|e| e.item.track.id == id)
            .unwrap()
            .uid
    }

    #[test]
    fn rows_move_within_their_own_section() {
        let q = queue();
        let mut panel = QueuePanel::default();
        let mut send = |message| panel.update(message, &q);
        assert_eq!(
            send(Message::MoveDown(uid(&q, "x0"))),
            Some(Playback::MoveAdded { from: 0, to: 1 })
        );
        assert_eq!(send(Message::MoveDown(uid(&q, "x1"))), None);
        assert_eq!(send(Message::MoveUp(uid(&q, "x0"))), None);
        assert_eq!(
            send(Message::MoveUp(uid(&q, "s3"))),
            Some(Playback::MoveUpcoming { from: 2, to: 1 })
        );
        assert_eq!(send(Message::MoveUp(uid(&q, "s1"))), None);
        assert_eq!(send(Message::MoveUp(uid(&q, "s0"))), None);
    }

    #[test]
    fn play_and_remove_name_the_entry() {
        let q = queue();
        let mut panel = QueuePanel::default();
        let s2 = uid(&q, "s2");
        assert_eq!(
            panel.update(Message::Play(s2), &q),
            Some(Playback::SkipTo(s2))
        );
        assert_eq!(
            panel.update(Message::Remove(s2), &q),
            Some(Playback::Remove(s2))
        );
        assert_eq!(panel.update(Message::Remove(uid(&q, "s0")), &q), None);
    }

    #[test]
    fn keys_act_on_the_selected_row() {
        let q = queue();
        let mut panel = QueuePanel::default();
        assert_eq!(panel.update(Message::RemoveSelected, &q), None);

        let x1 = uid(&q, "x1");
        panel.update(Message::Select(x1), &q);
        assert_eq!(
            panel.update(Message::MoveSelectedUp, &q),
            Some(Playback::MoveAdded { from: 1, to: 0 })
        );
        assert_eq!(panel.update(Message::MoveSelectedDown, &q), None);
        assert_eq!(
            panel.update(Message::RemoveSelected, &q),
            Some(Playback::Remove(x1))
        );
        assert_eq!(panel.selected, Some(uid(&q, "s1")));
    }

    #[test]
    fn saving_takes_the_listed_songs_in_order() {
        let q = queue();
        assert_eq!(shown_track_ids(&q), ["s0", "x0", "x1", "s1", "s2", "s3"]);
        assert!(shown_track_ids(&PlayQueue::default()).is_empty());
    }

    #[test]
    fn removing_the_last_row_selects_the_one_before() {
        let q = queue();
        let mut panel = QueuePanel::default();
        let s3 = uid(&q, "s3");
        panel.update(Message::Select(s3), &q);
        panel.update(Message::RemoveSelected, &q);
        assert_eq!(panel.selected, Some(uid(&q, "s2")));
    }

    #[test]
    fn a_queue_with_a_local_song_is_one_a_jellyfin_playlist_cant_hold() {
        let q = queue();
        assert!(!shows_local(&q, 2));
        let q = q.add(vec![SourcedTrack::new(2, test_track("l1", "l1"))]);
        assert!(shows_local(&q, 2));
    }
}
