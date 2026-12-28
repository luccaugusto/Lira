//! The application shell: picks the sign-in screen or the signed-in layout, and routes
//! messages to screens.
//!
//! **Screens.** A screen is a module in `screen/` with a state struct, its own `Message` enum
//! and these methods:
//! - `update(&mut self, message, &Services) -> Task<Message>`: the only place a screen touches
//!   services. It clones what it needs (`Arc`s, the `Store`, the client) into the returned task.
//! - `view(&self, …) -> Element<Message>`: renders screen state only; it gets plain data
//!   (such as the signed-in `Account`) as arguments, never services.
//! - `subscription(&self, &Services) -> Subscription<Message>` when it follows live state.
//!
//! The app wraps each screen's messages in a [`Message`] variant and maps tasks, elements and
//! subscriptions with that variant.
//!
//! **State from services.** Services publish state through `tokio::sync::watch` channels; use
//! [`watch`] to turn one into a subscription that emits the current value and then every
//! change. Screens that show database data subscribe to `store.changes(topic)` the same way
//! and re-run their queries on each value. App-wide switches (signed in or out) follow the
//! session's watch channel rather than screen return values, so a screen only has to call the
//! service.
//!
//! **Outcomes after a switch.** A screen task can finish after the app has left that screen
//! (signing out ends the shell before the sign-out task reports). The app matches such
//! messages before routing by state and shows failures in [`App`]'s notice, which stays on
//! top of every state until dismissed.

use std::hash::{Hash, Hasher};

use iced::widget::{button, center, column, container, row, rule, text};
use iced::{Element, Fill, Subscription, Task, Theme, keyboard};
use lira_core::model::Account;
use tokio::sync::watch as tokio_watch;

use crate::message::Message;
use crate::screen::{account, signin};
use crate::services::Services;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Home,
    Albums,
    Artists,
    Songs,
    Playlists,
    Favourites,
    Downloads,
    Account,
}

impl Section {
    const ALL: [Section; 8] = [
        Section::Home,
        Section::Albums,
        Section::Artists,
        Section::Songs,
        Section::Playlists,
        Section::Favourites,
        Section::Downloads,
        Section::Account,
    ];

    fn label(self) -> &'static str {
        match self {
            Section::Home => "Home",
            Section::Albums => "Albums",
            Section::Artists => "Artists",
            Section::Songs => "Songs",
            Section::Playlists => "Playlists",
            Section::Favourites => "Favourites",
            Section::Downloads => "Downloads",
            Section::Account => "Account",
        }
    }
}

pub struct App {
    services: Services,
    theme: Theme,
    state: State,
    notice: Option<String>,
}

enum State {
    /// Restoring the saved session.
    Starting,
    SignedOut(signin::SignIn),
    SignedIn(Shell),
}

/// The signed-in layout: sidebar and content.
struct Shell {
    account: Account,
    section: Section,
    account_screen: account::AccountScreen,
}

impl Shell {
    fn new(account: Account, services: &Services) -> Self {
        Self {
            account,
            section: Section::Home,
            account_screen: account::AccountScreen::new(services),
        }
    }
}

impl App {
    pub fn new(services: Services, dark: bool) -> (Self, Task<Message>) {
        let session = services.session.clone();
        let restore = Task::perform(async move { session.restore().await }, |result| {
            Message::Restored(result.map_err(|e| e.to_string()))
        });
        let app = Self {
            services,
            theme: crate::theme::theme(dark),
            state: State::Starting,
            notice: None,
        };
        (app, restore)
    }

    pub fn theme(&self) -> Theme {
        self.theme.clone()
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Restored(result) => {
                let account = result.unwrap_or_else(|error| {
                    tracing::error!("couldn't restore the session: {error}");
                    None
                });
                self.show(account);
                Task::none()
            }
            Message::AccountChanged(account) => {
                if !matches!(self.state, State::Starting) {
                    self.show(account);
                }
                Task::none()
            }
            Message::Navigate(section) => {
                if let State::SignedIn(shell) = &mut self.state {
                    shell.section = section;
                }
                Task::none()
            }
            Message::Quit => iced::exit(),
            Message::DismissNotice => {
                self.notice = None;
                Task::none()
            }
            Message::Account(account::Message::SignedOut(result)) => {
                if let Err(error) = result {
                    tracing::error!("couldn't remove the account's local data: {error}");
                    self.notice = Some(format!(
                        "Signed out, but some of this account's data couldn't be removed: {error}"
                    ));
                }
                Task::none()
            }
            Message::SignIn(message) => match &mut self.state {
                State::SignedOut(screen) => {
                    screen.update(message, &self.services).map(Message::SignIn)
                }
                _ => Task::none(),
            },
            Message::Account(message) => match &mut self.state {
                State::SignedIn(shell) => shell
                    .account_screen
                    .update(message, &self.services)
                    .map(Message::Account),
                _ => Task::none(),
            },
        }
    }

    /// Switches between the sign-in screen and the shell, keeping the shell when only the
    /// account's details changed.
    fn show(&mut self, account: Option<Account>) {
        match (account, &mut self.state) {
            (Some(account), State::SignedIn(shell)) if shell.account.id == account.id => {
                shell.account = account;
            }
            (Some(account), _) => self.state = State::SignedIn(Shell::new(account, &self.services)),
            (None, State::SignedOut(_)) => {}
            (None, _) => self.state = State::SignedOut(signin::SignIn::new()),
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let content = match &self.state {
            State::Starting => center(text("Lira").size(28)).into(),
            State::SignedOut(screen) => screen.view().map(Message::SignIn),
            State::SignedIn(shell) => shell_view(shell),
        };
        let Some(notice) = &self.notice else {
            return content;
        };
        let banner = container(
            row![
                text(notice).style(text::danger).width(Fill),
                button(text("Dismiss"))
                    .on_press(Message::DismissNotice)
                    .style(button::text),
            ]
            .spacing(8)
            .padding(8),
        )
        .style(container::bordered_box);
        column![banner, content].into()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let quit = keyboard::listen().filter_map(|event| match event {
            keyboard::Event::KeyPressed { key, modifiers, .. }
                if modifiers.command() && key.as_ref() == keyboard::Key::Character("q") =>
            {
                Some(Message::Quit)
            }
            _ => None,
        });
        // Not before the restore finishes, so the initial "nobody" cannot flash the sign-in.
        let account = match self.state {
            State::Starting => Subscription::none(),
            _ => watch("account", self.services.session.account()).map(Message::AccountChanged),
        };
        Subscription::batch([quit, account])
    }
}

fn shell_view(shell: &Shell) -> Element<'_, Message> {
    let entries = Section::ALL.iter().map(|&section| {
        let style = if section == shell.section {
            button::primary
        } else {
            button::text
        };
        button(text(section.label()))
            .width(Fill)
            .style(style)
            .on_press(Message::Navigate(section))
            .into()
    });
    let sidebar = container(
        column![text("Lira").size(22), column(entries).spacing(2)]
            .spacing(16)
            .padding(12),
    )
    .width(180)
    .height(Fill);

    let content: Element<'_, Message> = match shell.section {
        Section::Account => shell
            .account_screen
            .view(&shell.account)
            .map(Message::Account),
        _ => center(text("Nothing here yet.")).into(),
    };

    row![
        sidebar,
        rule::vertical(1),
        container(content).width(Fill).height(Fill)
    ]
    .into()
}

/// A subscription that emits `rx`'s current value, then every new one. `id` names the
/// subscription: two calls with the same id are one subscription, so include anything that
/// changes which channel is watched (such as an account id) in it.
pub fn watch<I, T>(id: I, rx: tokio_watch::Receiver<T>) -> Subscription<T>
where
    I: Hash + 'static,
    T: Clone + Send + Sync + 'static,
{
    struct Watched<I, T> {
        id: I,
        rx: tokio_watch::Receiver<T>,
    }

    impl<I: Hash, T> Hash for Watched<I, T> {
        fn hash<H: Hasher>(&self, state: &mut H) {
            self.id.hash(state);
        }
    }

    Subscription::run_with(Watched { id, rx }, |watched| {
        futures::stream::unfold((watched.rx.clone(), true), |(mut rx, first)| async move {
            if !first {
                rx.changed().await.ok()?;
            }
            let value = rx.borrow_and_update().clone();
            Some((value, (rx, false)))
        })
    })
}
