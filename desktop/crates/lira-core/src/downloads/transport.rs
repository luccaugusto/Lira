use std::io;
use std::time::Duration;

use futures::StreamExt;
use futures::stream::BoxStream;

/// An answer to a download request.
pub struct DownloadResponse {
    pub status: u16,
    /// For a 206 answer, the byte the body starts at.
    pub range_start: Option<u64>,
    /// The whole file's size, when the server said.
    pub total_bytes: Option<u64>,
    pub body: BoxStream<'static, io::Result<Vec<u8>>>,
}

/// Fetches files over HTTP.
#[async_trait::async_trait]
pub trait DownloadTransport: Send + Sync {
    /// Asks for `url` from byte `from_byte` on; a server that can't resume answers 200 with the
    /// whole file.
    async fn open(
        &self,
        url: &str,
        headers: &[(String, String)],
        from_byte: u64,
    ) -> io::Result<DownloadResponse>;
}

const TIMEOUT: Duration = Duration::from_secs(30);

pub struct HttpDownloadTransport {
    http: reqwest::Client,
}

impl HttpDownloadTransport {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("Lira/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(TIMEOUT)
            // A read that stalls this long counts as a lost connection.
            .read_timeout(TIMEOUT)
            .build()
            .expect("HTTP client configuration is valid");
        Self { http }
    }
}

impl Default for HttpDownloadTransport {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl DownloadTransport for HttpDownloadTransport {
    async fn open(
        &self,
        url: &str,
        headers: &[(String, String)],
        from_byte: u64,
    ) -> io::Result<DownloadResponse> {
        use reqwest::header::{ACCEPT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE, HeaderName, RANGE};

        // Compressed answers would hide the real file size.
        let mut request = self.http.get(url).header(ACCEPT_ENCODING, "identity");
        for (name, value) in headers {
            request = request.header(name.as_str(), value.as_str());
        }
        if from_byte > 0 {
            request = request.header(RANGE, format!("bytes={from_byte}-"));
        }
        let response = request.send().await.map_err(io::Error::other)?;

        let status = response.status().as_u16();
        let header = |name: HeaderName| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let length = header(CONTENT_LENGTH).and_then(|v| v.trim().parse::<u64>().ok());
        let range = header(CONTENT_RANGE).and_then(|v| parse_content_range(&v));
        let body = response
            .bytes_stream()
            .map(|chunk| chunk.map(|b| b.to_vec()).map_err(io::Error::other))
            .boxed();
        Ok(DownloadResponse {
            status,
            range_start: range.map(|r| r.0),
            total_bytes: if status == 206 {
                range.and_then(|r| r.1)
            } else {
                length
            },
            body,
        })
    }
}

/// "bytes 100-999/1000" to (100, Some(1000)); the total is `None` when the server sends "*".
pub fn parse_content_range(value: &str) -> Option<(u64, Option<u64>)> {
    let rest = value.trim().strip_prefix("bytes ")?;
    let (range, total) = rest.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    end.parse::<u64>().ok()?;
    let total = match total {
        "*" => None,
        t => Some(t.parse().ok()?),
    };
    Some((start.parse().ok()?, total))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_range_gives_the_start_and_the_total() {
        assert_eq!(
            parse_content_range("bytes 100-999/1000"),
            Some((100, Some(1000)))
        );
        assert_eq!(parse_content_range(" bytes 0-9/* "), Some((0, None)));
        assert_eq!(parse_content_range("bytes */1000"), None);
        assert_eq!(parse_content_range("items 0-9/10"), None);
    }
}
