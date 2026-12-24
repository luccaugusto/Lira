/// The file each downloaded song is stored as: the original, or a smaller copy the server converts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DownloadQuality {
    #[default]
    Original,
    Opus128,
    Opus192,
    Opus320,
    Aac128,
    Aac192,
    Aac320,
}

impl DownloadQuality {
    pub const ALL: [DownloadQuality; 7] = [
        Self::Original,
        Self::Opus128,
        Self::Opus192,
        Self::Opus320,
        Self::Aac128,
        Self::Aac192,
        Self::Aac320,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Original => "Original file",
            Self::Opus128 => "Opus 128 kbps",
            Self::Opus192 => "Opus 192 kbps",
            Self::Opus320 => "Opus 320 kbps",
            Self::Aac128 => "AAC 128 kbps",
            Self::Aac192 => "AAC 192 kbps",
            Self::Aac320 => "AAC 320 kbps",
        }
    }

    /// `None` for the original file.
    pub fn codec(self) -> Option<&'static str> {
        match self {
            Self::Original => None,
            Self::Opus128 | Self::Opus192 | Self::Opus320 => Some("opus"),
            Self::Aac128 | Self::Aac192 | Self::Aac320 => Some("aac"),
        }
    }

    pub fn container(self) -> Option<&'static str> {
        match self {
            Self::Original => None,
            Self::Opus128 | Self::Opus192 | Self::Opus320 => Some("ogg"),
            Self::Aac128 | Self::Aac192 | Self::Aac320 => Some("aac"),
        }
    }

    pub fn bitrate_kbps(self) -> Option<u32> {
        match self {
            Self::Original => None,
            Self::Opus128 | Self::Aac128 => Some(128),
            Self::Opus192 | Self::Aac192 => Some(192),
            Self::Opus320 | Self::Aac320 => Some(320),
        }
    }

    pub fn file_extension(self) -> &'static str {
        match self {
            Self::Original => "orig",
            Self::Opus128 => "opus128",
            Self::Opus192 => "opus192",
            Self::Opus320 => "opus320",
            Self::Aac128 => "aac128",
            Self::Aac192 => "aac192",
            Self::Aac320 => "aac320",
        }
    }

    /// Stable id stored in settings and the database; the same names the Android app stores.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Opus128 => "Opus128",
            Self::Opus192 => "Opus192",
            Self::Opus320 => "Opus320",
            Self::Aac128 => "Aac128",
            Self::Aac192 => "Aac192",
            Self::Aac320 => "Aac320",
        }
    }

    /// Falls back to [`DownloadQuality::Original`] for unknown or missing values.
    pub fn from_stored(value: Option<&str>) -> Self {
        value.and_then(|v| v.parse().ok()).unwrap_or_default()
    }
}

impl std::str::FromStr for DownloadQuality {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, ()> {
        Self::ALL
            .into_iter()
            .find(|q| q.as_str() == value)
            .ok_or(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_and_unknown_falls_back_to_original() {
        for q in DownloadQuality::ALL {
            assert_eq!(q.as_str().parse(), Ok(q));
        }
        assert_eq!(
            DownloadQuality::from_stored(Some("nope")),
            DownloadQuality::Original
        );
        assert_eq!(
            DownloadQuality::from_stored(None),
            DownloadQuality::Original
        );
    }

    #[test]
    fn original_has_no_transcoding_parameters() {
        let q = DownloadQuality::Original;
        assert_eq!(
            (
                q.codec(),
                q.container(),
                q.bitrate_kbps(),
                q.file_extension()
            ),
            (None, None, None, "orig")
        );
    }

    #[test]
    fn transcoded_entries_match_the_android_table() {
        let q = DownloadQuality::Opus192;
        assert_eq!(
            (
                q.label(),
                q.codec(),
                q.container(),
                q.bitrate_kbps(),
                q.file_extension()
            ),
            (
                "Opus 192 kbps",
                Some("opus"),
                Some("ogg"),
                Some(192),
                "opus192"
            )
        );
        let q = DownloadQuality::Aac320;
        assert_eq!(
            (
                q.label(),
                q.codec(),
                q.container(),
                q.bitrate_kbps(),
                q.file_extension()
            ),
            (
                "AAC 320 kbps",
                Some("aac"),
                Some("aac"),
                Some(320),
                "aac320"
            )
        );
    }
}
