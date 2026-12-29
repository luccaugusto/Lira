use crate::client::JellyfinClient;
use lira_core::downloads::quality::DownloadQuality;
use lira_core::server::DownloadSource;

impl JellyfinClient {
    fn signed_in_base(&self) -> Option<String> {
        self.token().map(|_| self.base_url())
    }

    /// The original file, unconverted. `None` while signed out. The token is not in the URL:
    /// send `stream_headers()` with it.
    pub fn stream_url(&self, track_id: &str) -> Option<String> {
        let base = self.signed_in_base()?;
        Some(format!("{base}/Audio/{track_id}/stream?static=true"))
    }

    /// The song in `quality`: the original file, or a copy the server converts as it sends it.
    pub fn download_url(&self, track_id: &str, quality: DownloadQuality) -> Option<String> {
        let (Some(container), Some(codec)) = (quality.container(), quality.codec()) else {
            return self.stream_url(track_id);
        };
        let base = self.signed_in_base()?;
        let bitrate = quality
            .bitrate_kbps()
            .map(|kbps| format!("&audioBitRate={}", kbps * 1000))
            .unwrap_or_default();
        Some(format!(
            "{base}/Audio/{track_id}/stream.{container}?static=false&audioCodec={codec}{bitrate}&maxAudioChannels=2"
        ))
    }

    /// A square-bounded primary image of `size` pixels. `tag` busts caches when the image changes.
    pub fn cover_url(&self, item_id: &str, tag: &str, size: u32) -> Option<String> {
        let base = self.signed_in_base()?;
        Some(format!(
            "{base}/Items/{item_id}/Images/Primary?tag={tag}&maxWidth={size}&maxHeight={size}&quality=90"
        ))
    }

    /// The full `Authorization` header, for requests made through reqwest.
    pub fn auth_headers(&self) -> Vec<(String, String)> {
        vec![("Authorization".to_string(), self.authorization(true))]
    }

    /// Only `X-Emby-Token`: mpv splits `http-header-fields` on commas, which the full header contains.
    /// Empty while signed out.
    pub fn stream_headers(&self) -> Vec<(String, String)> {
        self.token()
            .map(|token| vec![("X-Emby-Token".to_string(), token)])
            .unwrap_or_default()
    }
}

/// Pixel size of the covers stored with downloads; large enough for the biggest cover the app shows.
pub const DOWNLOAD_COVER_SIZE: u32 = 600;

impl DownloadSource for JellyfinClient {
    fn song_url(&self, track_id: &str, quality: DownloadQuality) -> Option<String> {
        self.download_url(track_id, quality)
    }

    fn cover_url(&self, item_id: &str, tag: &str) -> Option<String> {
        JellyfinClient::cover_url(self, item_id, tag, DOWNLOAD_COVER_SIZE)
    }

    fn headers(&self) -> Vec<(String, String)> {
        self.auth_headers()
    }
}
