//! The signed-in account: server, user, moving to a new address, signing out.

use iced::widget::{button, column, row, text, text_input};
use iced::{Element, Subscription, Task};
use lira_core::model::Account;
use lira_core::session::ServerMove;
use lira_core::sync::SyncStatus;

use crate::app::watch;
use crate::services::Services;
use crate::syncing;

pub struct AccountScreen {
    address: String,
    status: Option<Status>,
    busy: bool,
    secret_fallback: bool,
    sync: SyncStatus,
}

enum Status {
    Info(String),
    Error(String),
}

#[derive(Debug, Clone)]
pub enum Message {
    AddressChanged(String),
    Move,
    Moved(Result<ServerMove, String>),
    SyncNow,
    SyncStatus(SyncStatus),
    SignOut,
    /// Arrives after the app has left the shell, so the app handles it.
    SignedOut(Result<(), String>),
    /// Handled by the app.
    SignIn,
}

impl AccountScreen {
    pub fn new(services: &Services) -> Self {
        Self {
            address: String::new(),
            status: None,
            busy: false,
            secret_fallback: services.session.is_secret_fallback(),
            sync: SyncStatus::Idle,
        }
    }

    pub fn update(&mut self, message: Message, services: &Services) -> Task<Message> {
        match message {
            Message::AddressChanged(value) => {
                self.address = value;
                Task::none()
            }
            Message::Move => {
                self.busy = true;
                self.status = None;
                let manager = services.session.clone();
                let input = self.address.clone();
                Task::perform(async move { manager.move_server(&input).await }, |result| {
                    Message::Moved(result.map_err(|e| e.to_string()))
                })
            }
            Message::Moved(result) => {
                self.busy = false;
                self.status = Some(match result {
                    Ok(ServerMove::Moved) => {
                        self.address.clear();
                        Status::Info("Moved to the new address.".into())
                    }
                    Ok(ServerMove::InvalidAddress) => {
                        Status::Error("That isn't a server address.".into())
                    }
                    Ok(ServerMove::NotFound) => {
                        Status::Error("No Jellyfin server answered at that address.".into())
                    }
                    Ok(ServerMove::DifferentServer) => Status::Error(
                        "That address is a different Jellyfin server. Sign out to use it.".into(),
                    ),
                    Err(error) => Status::Error(error),
                });
                Task::none()
            }
            Message::SyncNow => {
                let services = services.clone();
                Task::future(async move { services.request_sync() }).discard()
            }
            Message::SyncStatus(status) => {
                self.sync = status;
                Task::none()
            }
            Message::SignOut => {
                self.busy = true;
                self.status = None;
                let manager = services.session.clone();
                Task::perform(async move { manager.sign_out().await }, |result| {
                    Message::SignedOut(result.map_err(|e| e.to_string()))
                })
            }
            Message::SignedOut(_) | Message::SignIn => Task::none(),
        }
    }

    pub fn subscription(&self, services: &Services) -> Subscription<Message> {
        watch("account-sync", services.sync.status()).map(Message::SyncStatus)
    }

    /// With no Jellyfin `account`, offers to sign in to one.
    pub fn view<'a>(&'a self, account: Option<&'a Account>) -> Element<'a, Message> {
        let Some(account) = account else {
            return column![
                text("Account").size(24),
                text("Lira is playing local files only."),
                button(text("Sign in to Jellyfin"))
                    .on_press(Message::SignIn)
                    .style(button::primary),
            ]
            .spacing(16)
            .padding(24)
            .max_width(560)
            .into();
        };
        let idle = !self.busy;
        let can_move = idle && !self.address.trim().is_empty();
        let mut content = column![
            text("Account").size(24),
            text(format!(
                "Server: {} ({})",
                account.server_name, account.server_url
            )),
            text(format!("User: {}", account.user_name)),
        ]
        .spacing(8);
        if self.secret_fallback {
            content = content.push(text("Session stored in a plain file (no keyring found)"));
        }
        content = content.push(text("Change server address").size(18)).push(
            row![
                text_input("New address", &self.address)
                    .on_input_maybe(idle.then_some(Message::AddressChanged))
                    .on_submit_maybe(can_move.then_some(Message::Move))
                    .padding(8),
                button(text("Change"))
                    .on_press_maybe(can_move.then_some(Message::Move))
                    .style(button::secondary),
            ]
            .spacing(8),
        );
        match &self.status {
            Some(Status::Info(info)) => content = content.push(text(info)),
            Some(Status::Error(error)) => content = content.push(text(error).style(text::danger)),
            None => {}
        }
        let syncing = matches!(self.sync, SyncStatus::Running { .. });
        content = content.push(text("Library").size(18));
        if let Some(progress) = syncing::progress(&self.sync) {
            content = content.push(text(progress.label));
        } else if let Some(failure) = syncing::failure(&self.sync) {
            content = content.push(text(failure).style(text::danger));
        }
        content = content.push(
            button(text("Sync now"))
                .on_press_maybe((!syncing).then_some(Message::SyncNow))
                .style(button::secondary),
        );
        content = content.push(
            button(text("Sign out"))
                .on_press_maybe(idle.then_some(Message::SignOut))
                .style(button::danger),
        );
        content.spacing(16).padding(24).max_width(560).into()
    }
}
