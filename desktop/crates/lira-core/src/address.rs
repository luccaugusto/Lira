use regex::Regex;
use std::sync::LazyLock;

const DEFAULT_HTTP_PORT: u16 = 8096;

static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:([A-Za-z][A-Za-z0-9+.-]*)://)?(\[[0-9A-Fa-f:]+\]|[^/:?#]*)(?::([0-9]{1,5}))?(/[^?#]*)?$")
        .unwrap()
});

/// Turns what the user typed as a server address into the base URLs worth probing, most likely first.
///
/// Returns an empty list when the input cannot be a server address.
pub fn server_address_candidates(input: &str) -> Vec<String> {
    let trimmed = input.trim().trim_end_matches('/');
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return Vec::new();
    }

    let Some(caps) = ADDRESS.captures(trimmed) else {
        return Vec::new();
    };
    let group = |i| caps.get(i).map_or("", |m| m.as_str());
    let (scheme, host, port, path) = (group(1), group(2), group(3), group(4));
    if host.is_empty() {
        return Vec::new();
    }

    let scheme = scheme.to_lowercase();
    if !scheme.is_empty() && scheme != "http" && scheme != "https" {
        return Vec::new();
    }

    let port_part = if port.is_empty() {
        String::new()
    } else {
        match port.parse::<u16>() {
            Ok(0) | Err(_) => return Vec::new(),
            Ok(port) => format!(":{port}"),
        }
    };
    if !scheme.is_empty() {
        vec![format!("{scheme}://{host}{port_part}{path}")]
    } else if !port.is_empty() {
        vec![
            format!("https://{host}{port_part}{path}"),
            format!("http://{host}{port_part}{path}"),
        ]
    } else {
        vec![
            format!("https://{host}{path}"),
            format!("http://{host}{path}"),
            format!("http://{host}:{DEFAULT_HTTP_PORT}{path}"),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn bare_host_tries_https_then_http_then_default_port() {
        assert_eq!(
            server_address_candidates("music.example.com"),
            strs(&[
                "https://music.example.com",
                "http://music.example.com",
                "http://music.example.com:8096"
            ])
        );
    }

    #[test]
    fn explicit_scheme_is_kept_as_is() {
        assert_eq!(
            server_address_candidates("http://10.0.0.5:8096"),
            strs(&["http://10.0.0.5:8096"])
        );
        assert_eq!(
            server_address_candidates("HTTPS://example.com/jellyfin/"),
            strs(&["https://example.com/jellyfin"])
        );
    }

    #[test]
    fn explicit_port_tries_both_schemes() {
        assert_eq!(
            server_address_candidates("  example.com:8920/ "),
            strs(&["https://example.com:8920", "http://example.com:8920"])
        );
    }

    #[test]
    fn subpath_is_kept() {
        assert_eq!(
            server_address_candidates("example.com/jf"),
            strs(&[
                "https://example.com/jf",
                "http://example.com/jf",
                "http://example.com:8096/jf"
            ])
        );
    }

    #[test]
    fn ipv6_host_is_supported() {
        assert_eq!(
            server_address_candidates("http://[::1]:8096"),
            strs(&["http://[::1]:8096"])
        );
    }

    #[test]
    fn invalid_input_gives_no_candidates() {
        for input in ["", "   ", "my server", "ftp://example.com", "https://"] {
            assert!(server_address_candidates(input).is_empty(), "{input:?}");
        }
    }

    #[test]
    fn port_out_of_range_gives_no_candidates() {
        for input in [
            "example.com:99999",
            "http://example.com:0",
            "example.com:65536",
        ] {
            assert!(server_address_candidates(input).is_empty(), "{input:?}");
        }
        assert_eq!(
            server_address_candidates("http://example.com:65535"),
            strs(&["http://example.com:65535"])
        );
    }
}
