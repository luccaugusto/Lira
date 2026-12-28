mod app;
mod covers;
mod demo;
mod message;
mod mpris;
mod mpv;
mod network;
mod player_bar;
mod queue_panel;
mod screen;
mod secrets;
mod services;
mod theme;
mod widget;

use anyhow::Context;

use crate::app::App;
use crate::secrets::Secrets;
use crate::services::Services;

fn main() -> anyhow::Result<()> {
    if std::env::args().any(|arg| arg == "--demo-list") {
        return Ok(demo::run()?);
    }
    let dirs = directories::ProjectDirs::from("dev", "lira", "lira")
        .context("no home directory to keep Lira's data in")?;
    let data_dir = dirs.data_dir().to_path_buf();
    std::fs::create_dir_all(&data_dir).with_context(|| format!("creating {data_dir:?}"))?;

    let secrets = Secrets::new(&data_dir);
    // iced starts its own runtime; this one only lives through the setup.
    let (services, dark) = tokio::runtime::Runtime::new()?.block_on(async {
        let services = Services::open(&data_dir, secrets).await?;
        anyhow::Ok((services, theme::prefers_dark().await))
    })?;

    iced::application(
        move || App::new(services.clone(), dark),
        App::update,
        App::view,
    )
    .title("Lira")
    .theme(App::theme)
    .subscription(App::subscription)
    .run()?;
    Ok(())
}
