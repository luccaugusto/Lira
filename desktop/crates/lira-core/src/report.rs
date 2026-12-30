use std::sync::Arc;
use std::time::Instant;

use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use crate::clock::Clock;
use crate::history::PlayHistory;
use crate::model::{Account, AccountId, PlayReport};
use crate::server::PlayReportServer;

const PROGRESS_INTERVAL_MS: i64 = 10_000;

/// Turns snapshots of the player into the start, progress and stop reports Jellyfin expects.
#[derive(Debug, Clone)]
pub struct PlayReportTracker {
    progress_interval_ms: i64,
    last_track_id: Option<String>,
    last_position_ms: i64,
    last_duration_ms: Option<i64>,
    last_paused: bool,
    last_report_at_ms: i64,
}

impl Default for PlayReportTracker {
    fn default() -> Self {
        Self::new(PROGRESS_INTERVAL_MS)
    }
}

impl PlayReportTracker {
    pub fn new(progress_interval_ms: i64) -> Self {
        Self {
            progress_interval_ms,
            last_track_id: None,
            last_position_ms: 0,
            last_duration_ms: None,
            last_paused: false,
            last_report_at_ms: 0,
        }
    }

    /// `track_id` is `None` when nothing is loaded or playback has ended.
    pub fn on_snapshot(
        &mut self,
        track_id: Option<&str>,
        position_ms: i64,
        duration_ms: Option<i64>,
        is_paused: bool,
        now_ms: i64,
    ) -> Vec<PlayReport> {
        let mut reports = Vec::new();
        if track_id != self.last_track_id.as_deref() {
            if let Some(previous) = self.last_track_id.take() {
                reports.push(PlayReport::Stopped {
                    track_id: previous,
                    position_ms: self.last_position_ms,
                    duration_ms: self.last_duration_ms,
                });
            }
            if let Some(track_id) = track_id {
                reports.push(PlayReport::Started {
                    track_id: track_id.to_owned(),
                    position_ms,
                    is_paused,
                });
            }
        } else if let Some(track_id) = track_id {
            let due = !is_paused && now_ms - self.last_report_at_ms >= self.progress_interval_ms;
            if is_paused != self.last_paused || due {
                reports.push(PlayReport::Progress {
                    track_id: track_id.to_owned(),
                    position_ms,
                    is_paused,
                });
            }
        }
        if !reports.is_empty() {
            self.last_report_at_ms = now_ms;
        }
        self.last_track_id = track_id.map(str::to_owned);
        self.last_position_ms = position_ms;
        self.last_duration_ms = duration_ms;
        self.last_paused = is_paused;
        reports
    }

    /// The current song reached its end at `position_ms`. Snapshots come a few seconds apart, so the last one may be
    /// short of the end. The next snapshot starts a new play, even of the same song.
    pub fn on_ended(&mut self, position_ms: i64) -> Vec<PlayReport> {
        let Some(track_id) = self.last_track_id.take() else {
            return Vec::new();
        };
        vec![PlayReport::Stopped {
            track_id,
            position_ms,
            duration_ms: self.last_duration_ms,
        }]
    }
}

struct Outgoing {
    report: PlayReport,
    account: AccountId,
    at_ms: i64,
}

/// Tells the server what this device plays, for play counts, "recently played" and the server dashboard.
/// Reports are sent in order on a task of their own. While offline, start and progress reports are dropped, and a
/// song played to the end goes to [`PlayHistory`] to be counted later. Only songs of the signed-in account are
/// reported.
pub struct PlayReporter {
    tracker: PlayReportTracker,
    started: Instant,
    account: watch::Receiver<Option<Account>>,
    /// The account the reported play started under; its later reports stay with it after a switch.
    play_account: Option<AccountId>,
    clock: Arc<dyn Clock>,
    outbox: mpsc::UnboundedSender<Outgoing>,
    worker: JoinHandle<()>,
}

impl PlayReporter {
    /// Must be called within a tokio runtime.
    pub fn spawn(
        server: Arc<dyn PlayReportServer>,
        history: PlayHistory,
        account: watch::Receiver<Option<Account>>,
        online: watch::Receiver<bool>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let (outbox, mut queued) = mpsc::unbounded_channel::<Outgoing>();
        let current_account = account.clone();
        let worker = tokio::spawn(async move {
            while let Some(outgoing) = queued.recv().await {
                let same_account = current_account
                    .borrow()
                    .as_ref()
                    .is_some_and(|a| a.id == outgoing.account);
                let sent =
                    *online.borrow() && same_account && server.send(&outgoing.report).await.is_ok();
                if !sent && outgoing.report.played_to_end() {
                    history
                        .record(outgoing.account, outgoing.report.track_id(), outgoing.at_ms)
                        .await;
                }
            }
        });
        Self {
            tracker: PlayReportTracker::default(),
            started: Instant::now(),
            account,
            play_account: None,
            clock,
            outbox,
            worker,
        }
    }

    /// `track` is the playing song and its account, `None` when nothing plays.
    pub fn update(
        &mut self,
        track: Option<(AccountId, &str)>,
        position_ms: i64,
        duration_ms: Option<i64>,
        is_paused: bool,
    ) {
        let signed_in = self.account.borrow().as_ref().map(|a| a.id);
        // A song of another account counts as nothing playing, which also stops a play when its account signs out.
        let track_id = track
            .filter(|(account, _)| Some(*account) == signed_in)
            .map(|(_, id)| id);
        let now_ms = self.started.elapsed().as_millis() as i64;
        let reports =
            self.tracker
                .on_snapshot(track_id, position_ms, duration_ms, is_paused, now_ms);
        self.post(reports);
    }

    /// The current song played to its end, at `position_ms`.
    pub fn ended(&mut self, position_ms: i64) {
        let reports = self.tracker.on_ended(position_ms);
        self.post(reports);
    }

    /// Waits until every report posted so far has been sent or kept for later.
    pub async fn close(self) {
        drop(self.outbox);
        let _ = self.worker.await;
    }

    fn post(&mut self, reports: Vec<PlayReport>) {
        if reports.is_empty() {
            return;
        }
        let signed_in = self.account.borrow().as_ref().map(|a| a.id);
        let at_ms = self.clock.now_ms();
        for report in reports {
            let account = match report {
                PlayReport::Started { .. } => {
                    self.play_account = signed_in;
                    signed_in
                }
                PlayReport::Progress { .. } => self.play_account.or(signed_in),
                PlayReport::Stopped { .. } => self.play_account.take().or(signed_in),
            };
            let Some(account) = account else {
                continue;
            };
            let _ = self.outbox.send(Outgoing {
                report,
                account,
                at_ms,
            });
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::clock::FakeClock;
    use crate::history::tests::{FakePlayHistoryServer, add_account, pending_ids};
    use crate::server::ServerError;
    use crate::store::Store;
    use std::sync::Mutex;

    fn started(track: &str, position_ms: i64, is_paused: bool) -> PlayReport {
        PlayReport::Started {
            track_id: track.into(),
            position_ms,
            is_paused,
        }
    }

    fn progress(track: &str, position_ms: i64, is_paused: bool) -> PlayReport {
        PlayReport::Progress {
            track_id: track.into(),
            position_ms,
            is_paused,
        }
    }

    fn stopped(track: &str, position_ms: i64, duration_ms: Option<i64>) -> PlayReport {
        PlayReport::Stopped {
            track_id: track.into(),
            position_ms,
            duration_ms,
        }
    }

    mod tracker {
        use super::*;

        fn tracker() -> PlayReportTracker {
            PlayReportTracker::new(10_000)
        }

        /// Starts song "a" and plays it up to `position_ms`.
        fn play_a(tracker: &mut PlayReportTracker, position_ms: i64) {
            tracker.on_snapshot(Some("a"), 0, Some(60_000), false, 0);
            tracker.on_snapshot(Some("a"), position_ms, Some(60_000), false, position_ms);
        }

        #[test]
        fn starting_a_song_reports_start() {
            let mut t = tracker();
            assert_eq!(
                t.on_snapshot(Some("a"), 0, Some(60_000), false, 0),
                [started("a", 0, false)]
            );
        }

        #[test]
        fn changing_song_stops_the_previous_at_its_last_position() {
            let mut t = tracker();
            play_a(&mut t, 4_000);
            assert_eq!(
                t.on_snapshot(Some("b"), 0, Some(30_000), false, 5_000),
                [stopped("a", 4_000, Some(60_000)), started("b", 0, false)]
            );
        }

        #[test]
        fn progress_is_reported_at_most_once_per_interval() {
            let mut t = tracker();
            t.on_snapshot(Some("a"), 0, Some(60_000), false, 0);
            assert_eq!(
                t.on_snapshot(Some("a"), 5_000, Some(60_000), false, 5_000),
                []
            );
            assert_eq!(
                t.on_snapshot(Some("a"), 10_000, Some(60_000), false, 10_000),
                [progress("a", 10_000, false)]
            );
            assert_eq!(
                t.on_snapshot(Some("a"), 15_000, Some(60_000), false, 15_000),
                []
            );
        }

        #[test]
        fn pausing_and_resuming_are_reported_right_away() {
            let mut t = tracker();
            t.on_snapshot(Some("a"), 0, Some(60_000), false, 0);
            assert_eq!(
                t.on_snapshot(Some("a"), 1_000, Some(60_000), true, 1_000),
                [progress("a", 1_000, true)]
            );
            assert_eq!(
                t.on_snapshot(Some("a"), 1_000, Some(60_000), true, 60_000),
                []
            );
            assert_eq!(
                t.on_snapshot(Some("a"), 1_000, Some(60_000), false, 61_000),
                [progress("a", 1_000, false)]
            );
        }

        #[test]
        fn stopping_playback_reports_stop() {
            let mut t = tracker();
            play_a(&mut t, 3_000);
            assert_eq!(
                t.on_snapshot(None, 0, None, true, 4_000),
                [stopped("a", 3_000, Some(60_000))]
            );
            assert_eq!(t.on_snapshot(None, 0, None, true, 5_000), []);
        }

        #[test]
        fn an_ended_song_stops_at_its_end_rather_than_the_last_snapshot() {
            let mut t = tracker();
            t.on_snapshot(Some("a"), 55_000, Some(60_000), false, 0);
            assert_eq!(t.on_ended(60_000), [stopped("a", 60_000, Some(60_000))]);
            assert_eq!(
                t.on_snapshot(Some("b"), 0, Some(30_000), false, 1_000),
                [started("b", 0, false)]
            );
        }

        #[test]
        fn a_repeated_song_starts_a_new_play() {
            let mut t = tracker();
            t.on_snapshot(Some("a"), 58_000, Some(60_000), false, 0);
            t.on_ended(60_000);
            assert_eq!(
                t.on_snapshot(Some("a"), 0, Some(60_000), false, 1_000),
                [started("a", 0, false)]
            );
        }

        #[test]
        fn ending_with_nothing_playing_reports_nothing() {
            assert_eq!(tracker().on_ended(1_000), []);
        }

        #[test]
        fn a_play_counts_from_ninety_percent() {
            assert!(stopped("a", 54_000, Some(60_000)).played_to_end());
            assert!(!stopped("a", 53_999, Some(60_000)).played_to_end());
            assert!(!stopped("a", 60_000, None).played_to_end());
        }
    }

    #[derive(Default)]
    pub(crate) struct FakePlayReportServer {
        pub sent: Mutex<Vec<PlayReport>>,
        pub failing: Mutex<bool>,
    }

    #[async_trait::async_trait]
    impl PlayReportServer for FakePlayReportServer {
        async fn send(&self, report: &PlayReport) -> Result<(), ServerError> {
            if *self.failing.lock().unwrap() {
                return Err(ServerError::Unreachable);
            }
            self.sent.lock().unwrap().push(report.clone());
            Ok(())
        }
    }

    const SONG_MS: i64 = 100_000;

    struct Fixture {
        store: Store,
        account: Account,
        signed_in: watch::Sender<Option<Account>>,
        online: watch::Sender<bool>,
        server: Arc<FakePlayReportServer>,
    }

    impl Fixture {
        async fn new() -> Self {
            let store = Store::open_in_memory().unwrap();
            let id = add_account(&store, "user").await;
            let account = store.account(id).await.unwrap().unwrap();
            Self {
                store,
                signed_in: watch::channel(Some(account.clone())).0,
                account,
                online: watch::channel(true).0,
                server: Arc::new(FakePlayReportServer::default()),
            }
        }

        fn reporter(&self) -> PlayReporter {
            let history = PlayHistory::new(
                self.store.clone(),
                Arc::new(FakePlayHistoryServer::default()),
            );
            PlayReporter::spawn(
                self.server.clone(),
                history,
                self.signed_in.subscribe(),
                self.online.subscribe(),
                Arc::new(FakeClock::new(1_000)),
            )
        }

        fn sent(&self) -> Vec<PlayReport> {
            self.server.sent.lock().unwrap().clone()
        }
    }

    /// Starts song "a", pauses it, and plays it to its end.
    fn play_to_end(reporter: &mut PlayReporter, account: AccountId) {
        reporter.update(Some((account, "a")), 0, Some(SONG_MS), false);
        reporter.update(Some((account, "a")), 1_000, Some(SONG_MS), true);
        reporter.ended(SONG_MS);
    }

    #[tokio::test]
    async fn sends_reports_in_order_when_online() {
        let f = Fixture::new().await;
        let mut reporter = f.reporter();
        play_to_end(&mut reporter, f.account.id);
        reporter.close().await;

        assert_eq!(
            f.sent(),
            [
                started("a", 0, false),
                progress("a", 1_000, true),
                stopped("a", SONG_MS, Some(SONG_MS)),
            ]
        );
        assert!(pending_ids(&f.store, f.account.id).await.is_empty());
    }

    #[tokio::test]
    async fn offline_keeps_a_finished_song_for_later_and_drops_the_rest() {
        let f = Fixture::new().await;
        f.online.send_replace(false);

        let mut reporter = f.reporter();
        play_to_end(&mut reporter, f.account.id);
        reporter.close().await;

        assert_eq!(f.sent(), []);
        assert_eq!(pending_ids(&f.store, f.account.id).await, ["a"]);
    }

    #[tokio::test]
    async fn keeps_a_finished_song_the_server_did_not_take() {
        let f = Fixture::new().await;
        *f.server.failing.lock().unwrap() = true;

        let mut reporter = f.reporter();
        play_to_end(&mut reporter, f.account.id);
        reporter.close().await;

        assert_eq!(pending_ids(&f.store, f.account.id).await, ["a"]);
    }

    #[tokio::test]
    async fn keeps_a_finished_song_for_the_account_that_played_it() {
        let f = Fixture::new().await;
        let other_id = add_account(&f.store, "other").await;
        let other = f.store.account(other_id).await.unwrap().unwrap();

        let mut reporter = f.reporter();
        play_to_end(&mut reporter, f.account.id);
        f.signed_in.send_replace(Some(other));
        reporter.close().await;

        assert_eq!(f.sent(), []);
        assert_eq!(pending_ids(&f.store, f.account.id).await, ["a"]);
        assert!(pending_ids(&f.store, other_id).await.is_empty());
    }

    #[tokio::test]
    async fn a_play_stopped_after_an_account_switch_stays_with_the_account_it_started_under() {
        let f = Fixture::new().await;
        f.online.send_replace(false);
        let other_id = add_account(&f.store, "other").await;
        let other = f.store.account(other_id).await.unwrap().unwrap();

        let mut reporter = f.reporter();
        reporter.update(Some((f.account.id, "a")), 0, Some(SONG_MS), false);
        reporter.update(Some((f.account.id, "a")), 95_000, Some(SONG_MS), false);
        f.signed_in.send_replace(Some(other));
        reporter.update(None, 0, None, true);
        reporter.close().await;

        assert_eq!(pending_ids(&f.store, f.account.id).await, ["a"]);
        assert!(pending_ids(&f.store, other_id).await.is_empty());
    }

    #[tokio::test]
    async fn a_local_song_is_never_reported_nor_kept_for_later() {
        let f = Fixture::new().await;
        let local = f.store.local_account().await.unwrap();

        let mut reporter = f.reporter();
        play_to_end(&mut reporter, local);
        reporter.close().await;
        f.online.send_replace(false);
        let mut reporter = f.reporter();
        play_to_end(&mut reporter, local);
        reporter.close().await;

        assert_eq!(f.sent(), []);
        assert!(pending_ids(&f.store, local).await.is_empty());
        assert!(pending_ids(&f.store, f.account.id).await.is_empty());
    }

    #[tokio::test]
    async fn signing_out_stops_the_play_under_the_account_it_started_under() {
        let f = Fixture::new().await;
        let mut reporter = f.reporter();
        reporter.update(Some((f.account.id, "a")), 0, Some(SONG_MS), false);
        reporter.update(Some((f.account.id, "a")), 95_000, Some(SONG_MS), false);
        f.signed_in.send_replace(None);
        reporter.update(Some((f.account.id, "a")), 96_000, Some(SONG_MS), false);
        reporter.close().await;

        assert!(
            !f.sent()
                .iter()
                .any(|r| matches!(r, PlayReport::Stopped { .. }))
        );
        assert_eq!(pending_ids(&f.store, f.account.id).await, ["a"]);
    }
}
