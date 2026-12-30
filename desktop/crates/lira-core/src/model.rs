use serde::{Deserialize, Serialize};

pub type AccountId = i64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountKind {
    Jellyfin,
    Local,
}

impl AccountKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AccountKind::Jellyfin => "jellyfin",
            AccountKind::Local => "local",
        }
    }
}

impl std::str::FromStr for AccountKind {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, ()> {
        match value {
            "jellyfin" => Ok(AccountKind::Jellyfin),
            "local" => Ok(AccountKind::Local),
            _ => Err(()),
        }
    }
}

/// A password, token or Quick Connect secret. Debug output never shows it; serializes as the
/// bare string.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

/// A signed-in account's identity on its server, without the access token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub server_id: String,
    pub server_url: String,
    pub server_name: String,
    pub user_id: String,
    pub user_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: AccountId,
    pub kind: AccountKind,
    pub server_id: String,
    pub server_url: String,
    pub server_name: String,
    pub user_id: String,
    pub user_name: String,
}

// Library structs carry no `account_id`: every store query is scoped to one account.

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub sort_name: String,
    pub image_tag: Option<String>,
    pub is_favorite: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Album {
    pub id: String,
    pub name: String,
    pub sort_name: String,
    pub artist_name: String,
    pub year: Option<i32>,
    pub image_tag: Option<String>,
    pub is_favorite: bool,
    pub date_created: Option<i64>,
}

/// Links an album to one of its artists; `position` orders the credits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumCredit {
    pub album_id: String,
    pub artist_id: String,
    pub position: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub name: String,
    pub album_id: Option<String>,
    pub album_name: Option<String>,
    pub artist_names: String,
    pub disc_number: Option<i32>,
    pub track_number: Option<i32>,
    pub duration_ms: Option<i64>,
    pub image_item_id: Option<String>,
    pub image_tag: Option<String>,
    pub is_favorite: bool,
    pub date_created: Option<i64>,
}

/// A track together with the account it belongs to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourcedTrack {
    pub account: AccountId,
    pub track: Track,
}

impl SourcedTrack {
    pub fn new(account: AccountId, track: Track) -> Self {
        Self { account, track }
    }

    /// `tracks`, all of `account`.
    pub fn all(account: AccountId, tracks: impl IntoIterator<Item = Track>) -> Vec<Self> {
        tracks
            .into_iter()
            .map(|track| Self::new(account, track))
            .collect()
    }

    pub fn track_ref(&self) -> TrackRef {
        TrackRef {
            account: self.account,
            id: self.track.id.clone(),
        }
    }
}

/// Names a track of any account.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TrackRef {
    pub account: AccountId,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub sort_name: String,
    pub image_tag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayReport {
    Started {
        track_id: String,
        position_ms: i64,
        is_paused: bool,
    },
    Progress {
        track_id: String,
        position_ms: i64,
        is_paused: bool,
    },
    Stopped {
        track_id: String,
        position_ms: i64,
        duration_ms: Option<i64>,
    },
}

const PLAYED_FRACTION: f64 = 0.9;

impl PlayReport {
    pub fn track_id(&self) -> &str {
        match self {
            PlayReport::Started { track_id, .. }
            | PlayReport::Progress { track_id, .. }
            | PlayReport::Stopped { track_id, .. } => track_id,
        }
    }

    pub fn position_ms(&self) -> i64 {
        match self {
            PlayReport::Started { position_ms, .. }
            | PlayReport::Progress { position_ms, .. }
            | PlayReport::Stopped { position_ms, .. } => *position_ms,
        }
    }

    /// Whether a stop report counts as a play, by Jellyfin's default rule: past 90% of the song.
    pub fn played_to_end(&self) -> bool {
        match self {
            PlayReport::Stopped {
                position_ms,
                duration_ms: Some(duration),
                ..
            } => *duration > 0 && *position_ms as f64 >= *duration as f64 * PLAYED_FRACTION,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stopped(position_ms: i64, duration_ms: Option<i64>) -> PlayReport {
        PlayReport::Stopped {
            track_id: "t".into(),
            position_ms,
            duration_ms,
        }
    }

    #[test]
    fn played_to_end_needs_ninety_percent_of_a_known_duration() {
        assert!(stopped(90_000, Some(100_000)).played_to_end());
        assert!(!stopped(89_999, Some(100_000)).played_to_end());
        assert!(!stopped(90_000, None).played_to_end());
        assert!(!stopped(0, Some(0)).played_to_end());
    }

    #[test]
    fn account_kind_round_trips_through_its_stored_string() {
        for kind in [AccountKind::Jellyfin, AccountKind::Local] {
            assert_eq!(kind.as_str().parse(), Ok(kind));
        }
        assert_eq!("other".parse::<AccountKind>(), Err(()));
    }

    #[test]
    fn secret_is_redacted_in_debug_but_serialized_plainly() {
        let secret = Secret::new("hunter2");
        assert_eq!(format!("{secret:?}"), "[redacted]");
        assert_eq!(serde_json::to_string(&secret).unwrap(), "\"hunter2\"");
        assert_eq!(
            serde_json::from_str::<Secret>("\"hunter2\"").unwrap(),
            secret
        );
    }
}
