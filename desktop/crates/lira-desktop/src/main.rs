mod app;
mod content;
mod covers;
mod jellyfin;
mod library;
mod message;
mod mpris;
mod mpv;
mod navigation;
mod network;
mod player_bar;
mod playlist_picker;
mod queue_panel;
mod screen;
mod secrets;
mod services;
mod syncing;
mod theme;
mod widget;

use std::time::Duration;

use anyhow::Context;

use crate::app::App;
use crate::secrets::Secrets;
use crate::services::Services;

fn main() -> anyhow::Result<()> {
    let dirs = directories::ProjectDirs::from("dev", "lira", "lira")
        .context("no home directory to keep Lira's data in")?;
    let data_dir = dirs.data_dir().to_path_buf();
    std::fs::create_dir_all(&data_dir).with_context(|| format!("creating {data_dir:?}"))?;

    let secrets = Secrets::new(&data_dir);
    // iced runs its own runtime; this one carries the services' tasks, such as playback.
    let runtime = tokio::runtime::Runtime::new()?;
    let (services, dark) = runtime.block_on(async {
        let services = Services::open(&data_dir, secrets).await?;
        services.scan_local();
        anyhow::Ok((services, theme::prefers_dark().await))
    })?;

    let result = iced::application(
        move || App::new(services.clone(), dark),
        App::update,
        App::view,
    )
    .title("Lira")
    .theme(App::theme)
    .subscription(App::subscription)
    .window(iced::window::Settings {
        exit_on_close_request: false,
        platform_specific: iced::window::settings::PlatformSpecific {
            application_id: "lira".to_string(),
            ..Default::default()
        },
        ..Default::default()
    })
    .run();
    runtime.shutdown_timeout(Duration::from_secs(1));
    result?;
    Ok(())
}
