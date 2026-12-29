//! Wording for sync progress and failures.

use lira_core::server::LibraryKind;
use lira_core::sync::SyncStatus;

/// What the first-sync progress bar shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub label: String,
    /// 0 to 1; `None` until the server has said how many items there are.
    pub fraction: Option<f32>,
}

/// Progress of a library's first sync; later syncs run quietly.
pub fn first_sync(status: &SyncStatus) -> Option<Progress> {
    match status {
        SyncStatus::Running {
            first_sync: true, ..
        } => progress(status),
        _ => None,
    }
}

/// Progress of any running sync.
pub fn progress(status: &SyncStatus) -> Option<Progress> {
    let SyncStatus::Running {
        kind, done, total, ..
    } = status
    else {
        return None;
    };
    let Some(kind) = kind else {
        return Some(Progress {
            label: "Syncing your library…".into(),
            fraction: None,
        });
    };
    if *total == 0 {
        return Some(Progress {
            label: format!("Syncing {}…", kind_name(*kind)),
            fraction: None,
        });
    }
    Some(Progress {
        label: format!(
            "Syncing {}: {} of {}",
            kind_name(*kind),
            grouped(*done),
            grouped(*total)
        ),
        fraction: Some((*done as f32 / *total as f32).clamp(0.0, 1.0)),
    })
}

/// A one-line message for a failed sync.
pub fn failure(status: &SyncStatus) -> Option<String> {
    let SyncStatus::Failed(reason) = status else {
        return None;
    };
    let reason = reason.lines().next().unwrap_or_default().trim();
    Some(if reason.is_empty() {
        "Sync failed.".into()
    } else {
        format!("Sync failed: {reason}")
    })
}

fn kind_name(kind: LibraryKind) -> &'static str {
    match kind {
        LibraryKind::Artists => "artists",
        LibraryKind::Albums => "albums",
        LibraryKind::Tracks => "songs",
        LibraryKind::Playlists => "playlists",
    }
}

/// `12345` as `12,345`.
fn grouped(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(first_sync: bool, kind: Option<LibraryKind>, done: u32, total: u32) -> SyncStatus {
        SyncStatus::Running {
            first_sync,
            kind,
            done,
            total,
        }
    }

    #[test]
    fn the_first_sync_shows_kind_and_counts() {
        let status = running(true, Some(LibraryKind::Tracks), 12_000, 30_000);
        let progress = first_sync(&status).unwrap();
        assert_eq!(progress.label, "Syncing songs: 12,000 of 30,000");
        assert_eq!(progress.fraction, Some(0.4));
    }

    #[test]
    fn progress_waits_for_the_server_to_give_a_total() {
        let status = running(true, Some(LibraryKind::Albums), 0, 0);
        let progress = first_sync(&status).unwrap();
        assert_eq!(progress.label, "Syncing albums…");
        assert_eq!(progress.fraction, None);
        assert_eq!(
            first_sync(&running(true, None, 0, 0)).unwrap().label,
            "Syncing your library…"
        );
    }

    #[test]
    fn later_syncs_have_no_first_sync_bar_but_still_report_progress() {
        let status = running(false, Some(LibraryKind::Artists), 5, 10);
        assert_eq!(first_sync(&status), None);
        assert_eq!(progress(&status).unwrap().label, "Syncing artists: 5 of 10");
        assert_eq!(progress(&SyncStatus::Idle), None);
    }

    #[test]
    fn the_fraction_stays_within_the_bar() {
        let status = running(true, Some(LibraryKind::Tracks), 12, 10);
        assert_eq!(first_sync(&status).unwrap().fraction, Some(1.0));
    }

    #[test]
    fn failures_are_one_line() {
        assert_eq!(
            failure(&SyncStatus::Failed(
                "Couldn't reach the server.\nmore".into()
            )),
            Some("Sync failed: Couldn't reach the server.".into())
        );
        assert_eq!(
            failure(&SyncStatus::Failed(String::new())),
            Some("Sync failed.".into())
        );
        assert_eq!(failure(&SyncStatus::Idle), None);
    }

    #[test]
    fn counts_are_grouped_by_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_000), "1,000");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }
}
