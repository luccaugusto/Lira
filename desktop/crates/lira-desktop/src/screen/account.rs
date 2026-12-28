//! The signed-in account: server, user, moving to a new address, signing out.

use iced::widget::{button, column, row, text, text_input};
use iced::{Element, Task};
use lira_core::model::Account;
use lira_core::session::ServerMove;

use crate::services::Services;

pub struct AccountScreen {
    address: String,
    status: Option<Status>,
    busy: bool,
    secret_fallback: bool,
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
    SignOut,
    SignedOut(Result<(), String>),
}

impl AccountScreen {
    pub fn new(services: &Services) -> Self {
        Self {
            address: String::new(),
            status: None,
            busy: false,
            secret_fallback: services.session.is_secret_fallback(),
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
            Message::SignOut => {
                self.busy = true;
                self.status = None;
                let manager = services.session.clone();
                Task::perform(async move { manager.sign_out().await }, |result| {
                    Message::SignedOut(result.map_err(|e| e.to_string()))
                })
            }
            // On success the app leaves the shell when the session's account changes.
            Message::SignedOut(Ok(())) => Task::none(),
            Message::SignedOut(Err(error)) => {
                self.busy = false;
                self.status = Some(Status::Error(error));
                Task::none()
            }
        }
    }

    pub fn view<'a>(&'a self, account: &'a Account) -> Element<'a, Message> {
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
        content = content.push(
            button(text("Sign out"))
                .on_press_maybe(idle.then_some(Message::SignOut))
                .style(button::danger),
        );
        content.spacing(16).padding(24).max_width(560).into()
    }
}
