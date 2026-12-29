use lira_core::downloads::quality::DownloadQuality;
use lira_jellyfin::client::{DeviceInfo, JellyfinClient};

fn client(token: Option<&str>) -> JellyfinClient {
    let device = DeviceInfo {
        name: "box".into(),
        id: "dev-1".into(),
        version: "0.1.0".into(),
    };
    JellyfinClient::new("http://jelly.test:8096", device, token.map(str::to_string))
}

#[test]
fn stream_url_asks_for_the_original_file_without_the_token() {
    let url = client(Some("tok")).stream_url("abc").unwrap();

    assert_eq!(url, "http://jelly.test:8096/Audio/abc/stream?static=true");
}

#[test]
fn download_url_is_the_original_or_a_converted_copy() {
    let c = client(Some("tok"));

    assert_eq!(
        c.download_url("abc", DownloadQuality::Original).unwrap(),
        "http://jelly.test:8096/Audio/abc/stream?static=true"
    );
    assert_eq!(
        c.download_url("abc", DownloadQuality::Opus192).unwrap(),
        "http://jelly.test:8096/Audio/abc/stream.ogg?static=false&audioCodec=opus&audioBitRate=192000&maxAudioChannels=2"
    );
    assert_eq!(
        c.download_url("abc", DownloadQuality::Aac320).unwrap(),
        "http://jelly.test:8096/Audio/abc/stream.aac?static=false&audioCodec=aac&audioBitRate=320000&maxAudioChannels=2"
    );
}

#[test]
fn cover_url_is_sized_and_tagged() {
    let url = client(Some("tok")).cover_url("abc", "t1", 300).unwrap();

    assert_eq!(
        url,
        "http://jelly.test:8096/Items/abc/Images/Primary?tag=t1&maxWidth=300&maxHeight=300&quality=90"
    );
}

#[test]
fn urls_and_headers_are_absent_while_signed_out() {
    let c = client(None);

    assert_eq!(c.stream_url("abc"), None);
    assert_eq!(c.download_url("abc", DownloadQuality::Opus128), None);
    assert_eq!(c.cover_url("abc", "t1", 300), None);
    assert!(c.stream_headers().is_empty());
}

#[test]
fn stream_headers_carry_only_the_token() {
    let headers = client(Some("tok")).stream_headers();

    assert_eq!(
        headers,
        vec![("X-Emby-Token".to_string(), "tok".to_string())]
    );
}

#[test]
fn auth_headers_carry_the_full_authorization() {
    let headers = client(Some("tok")).auth_headers();

    assert_eq!(
        headers,
        vec![(
            "Authorization".to_string(),
            "MediaBrowser Client=\"Lira\", Device=\"box\", DeviceId=\"dev-1\", Version=\"0.1.0\", Token=\"tok\"".to_string()
        )]
    );
}

#[test]
fn download_source_uses_the_download_urls_and_full_auth_header() {
    use lira_core::server::DownloadSource;
    let c = client(Some("tok"));
    let source: &dyn DownloadSource = &c;

    assert_eq!(
        source.song_url("abc", DownloadQuality::Opus128),
        c.download_url("abc", DownloadQuality::Opus128)
    );
    assert_eq!(
        source.cover_url("abc", "t1").unwrap(),
        "http://jelly.test:8096/Items/abc/Images/Primary?tag=t1&maxWidth=600&maxHeight=600&quality=90"
    );
    assert_eq!(source.headers(), c.auth_headers());
    assert_eq!(
        client(None).song_url("abc", DownloadQuality::Original),
        None
    );
}
