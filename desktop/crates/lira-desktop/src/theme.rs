//! Lira's light and dark themes, picked from the desktop's colour-scheme preference.

use std::time::Duration;

use iced::theme::Palette;
use iced::{Color, Theme, color};

pub const ACCENT: Color = color!(0x7c5cff);

pub fn theme(dark: bool) -> Theme {
    if dark {
        Theme::custom(
            "Lira dark",
            Palette {
                primary: ACCENT,
                ..Palette::DARK
            },
        )
    } else {
        Theme::custom(
            "Lira light",
            Palette {
                primary: ACCENT,
                ..Palette::LIGHT
            },
        )
    }
}

/// Whether the desktop prefers dark, from the XDG portal; dark when it has no preference or
/// cannot be asked.
pub async fn prefers_dark() -> bool {
    match tokio::time::timeout(Duration::from_secs(2), color_scheme()).await {
        Ok(Ok(scheme)) => scheme != 2,
        Ok(Err(error)) => {
            tracing::info!("no colour-scheme preference: {error}");
            true
        }
        Err(_) => true,
    }
}

/// The portal's `color-scheme`: 0 no preference, 1 dark, 2 light.
async fn color_scheme() -> zbus::Result<u32> {
    let connection = zbus::Connection::session().await?;
    let key = ("org.freedesktop.appearance", "color-scheme");
    let call = |method: &'static str| {
        connection.call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            method,
            &key,
        )
    };
    // Portals older than version 2 only have the deprecated `Read`.
    let reply = match call("ReadOne").await {
        Ok(reply) => reply,
        Err(_) => call("Read").await?,
    };
    let body = reply.body();
    let mut value: zbus::Variant<'_> = body.deserialize()?;
    // `Read` wraps the value in one more variant than `ReadOne`.
    while let zbus::Variant::Variant(inner) = value {
        value = *inner;
    }
    u32::try_from(value)
}
