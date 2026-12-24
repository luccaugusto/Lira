use reqwest::{Method, RequestBuilder};
use std::sync::{Arc, RwLock};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub id: String,
    pub version: String,
}

struct State {
    base_url: String,
    token: Option<String>,
}

struct Inner {
    http: reqwest::Client,
    device: DeviceInfo,
    state: RwLock<State>,
    pub(crate) quick_connect_interval: Duration,
}

/// Shared handle to one Jellyfin server. Clones share the base URL and token, and both
/// can be changed through `&self`.
#[derive(Clone)]
pub struct JellyfinClient {
    inner: Arc<Inner>,
}

impl JellyfinClient {
    pub fn new(base_url: impl Into<String>, device: DeviceInfo, token: Option<String>) -> Self {
        Self::with_quick_connect_interval(base_url, device, token, Duration::from_secs(3))
    }

    #[doc(hidden)]
    pub fn with_quick_connect_interval(
        base_url: impl Into<String>,
        device: DeviceInfo,
        token: Option<String>,
        quick_connect_interval: Duration,
    ) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()
            .expect("HTTP client configuration is valid");
        Self {
            inner: Arc::new(Inner {
                http,
                device,
                state: RwLock::new(State {
                    base_url: base_url.into(),
                    token,
                }),
                quick_connect_interval,
            }),
        }
    }

    pub fn set_base_url(&self, base_url: impl Into<String>) {
        self.inner.state.write().unwrap().base_url = base_url.into();
    }

    pub fn set_token(&self, token: Option<String>) {
        self.inner.state.write().unwrap().token = token;
    }

    pub fn base_url(&self) -> String {
        self.inner.state.read().unwrap().base_url.clone()
    }

    pub fn token(&self) -> Option<String> {
        self.inner.state.read().unwrap().token.clone()
    }

    pub(crate) fn quick_connect_interval(&self) -> Duration {
        self.inner.quick_connect_interval
    }

    pub(crate) fn authorization(&self, with_token: bool) -> String {
        let d = &self.inner.device;
        let mut header = format!(
            "MediaBrowser Client=\"Lira\", Device=\"{}\", DeviceId=\"{}\", Version=\"{}\"",
            d.name, d.id, d.version
        );
        if with_token && let Some(token) = &self.inner.state.read().unwrap().token {
            header.push_str(&format!(", Token=\"{token}\""));
        }
        header
    }

    /// A request against the client's own base URL, carrying the token when one is set.
    pub(crate) fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let url = format!("{}{path}", self.base_url());
        self.inner
            .http
            .request(method, url)
            .header("Authorization", self.authorization(true))
    }

    /// A request against an explicit server, never carrying the token (used before sign-in).
    pub(crate) fn request_to(&self, base_url: &str, method: Method, path: &str) -> RequestBuilder {
        self.inner
            .http
            .request(method, format!("{base_url}{path}"))
            .header("Authorization", self.authorization(false))
    }
}
