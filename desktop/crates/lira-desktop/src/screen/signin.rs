//! Sign-in: a server address first, then a password or a Quick Connect code.

use iced::task::Handle;
use iced::widget::{button, center, column, container, row, text, text_input};
use iced::{Element, Task};
use lira_core::model::Secret;
use lira_jellyfin::connect::{QuickConnectState, ServerInfo, ServerLookup, SignInResult};

use crate::services::Services;

pub struct SignIn {
    step: Step,
    error: Option<String>,
    busy: bool,
}

enum Step {
    Address {
        input: String,
    },
    Credentials {
        server: ServerInfo,
        quick_connect: bool,
        user: String,
        password: Secret,
    },
    QuickConnect {
        server: ServerInfo,
        code: Option<String>,
        /// Dropping it stops the polling.
        _polling: Handle,
    },
}

#[derive(Debug, Clone)]
pub enum Message {
    AddressChanged(String),
    FindServer,
    Looked(ServerLookup, bool),
    UserChanged(String),
    PasswordChanged(Secret),
    SignIn,
    SignedIn(SignInResult),
    StartQuickConnect,
    QuickConnect(QuickConnectState),
    Saved(Result<(), String>),
    Back,
    /// Handled by the app.
    UseLocalFiles,
}

impl SignIn {
    pub fn new() -> Self {
        Self {
            step: Step::Address {
                input: String::new(),
            },
            error: None,
            busy: false,
        }
    }

    pub fn update(&mut self, message: Message, services: &Services) -> Task<Message> {
        match message {
            Message::AddressChanged(value) => {
                if let Step::Address { input } = &mut self.step {
                    *input = value;
                }
                Task::none()
            }
            Message::FindServer => {
                let Step::Address { input } = &self.step else {
                    return Task::none();
                };
                let input = input.clone();
                self.start();
                let client = services.client.clone();
                Task::future(async move {
                    let lookup = client.find_server(&input).await;
                    let quick_connect = match &lookup {
                        ServerLookup::Found(server) => client.quick_connect_enabled(server).await,
                        _ => false,
                    };
                    Message::Looked(lookup, quick_connect)
                })
            }
            Message::Looked(lookup, quick_connect) => {
                self.busy = false;
                match lookup {
                    ServerLookup::Found(server) => {
                        self.step = Step::Credentials {
                            server,
                            quick_connect,
                            user: String::new(),
                            password: Secret::default(),
                        };
                    }
                    ServerLookup::InvalidAddress => {
                        self.error = Some("That isn't a server address.".into());
                    }
                    ServerLookup::NotFound => {
                        self.error = Some("No Jellyfin server answered at that address.".into());
                    }
                }
                Task::none()
            }
            Message::UserChanged(value) => {
                if let Step::Credentials { user, .. } = &mut self.step {
                    *user = value;
                }
                Task::none()
            }
            Message::PasswordChanged(value) => {
                if let Step::Credentials { password, .. } = &mut self.step {
                    *password = value;
                }
                Task::none()
            }
            Message::SignIn => {
                let Step::Credentials {
                    server,
                    user,
                    password,
                    ..
                } = &self.step
                else {
                    return Task::none();
                };
                if user.trim().is_empty() {
                    self.error = Some("Enter your user name.".into());
                    return Task::none();
                }
                let (server, user, password) = (server.clone(), user.clone(), password.clone());
                self.start();
                let client = services.client.clone();
                Task::perform(
                    async move {
                        client
                            .sign_in(&server, user.trim(), password.expose())
                            .await
                    },
                    Message::SignedIn,
                )
            }
            Message::StartQuickConnect => {
                let Step::Credentials { server, .. } = &self.step else {
                    return Task::none();
                };
                let server = server.clone();
                let (task, handle) = Task::run(
                    services.client.quick_connect(&server),
                    Message::QuickConnect,
                )
                .abortable();
                self.error = None;
                self.step = Step::QuickConnect {
                    server,
                    code: None,
                    _polling: handle.abort_on_drop(),
                };
                task
            }
            Message::QuickConnect(QuickConnectState::Waiting(new_code)) => {
                if let Step::QuickConnect { code, .. } = &mut self.step {
                    *code = Some(new_code);
                }
                Task::none()
            }
            Message::QuickConnect(QuickConnectState::Done(result)) => {
                if !matches!(self.step, Step::QuickConnect { .. }) {
                    return Task::none();
                }
                self.busy = true;
                self.update(Message::SignedIn(result), services)
            }
            Message::SignedIn(result) => match result {
                SignInResult::Success(session, token) => {
                    let manager = services.session.clone();
                    Task::perform(
                        async move { manager.signed_in(&session, token.expose()).await },
                        |saved| Message::Saved(saved.map(|_| ()).map_err(|e| e.to_string())),
                    )
                }
                failure => {
                    self.fail(match failure {
                        SignInResult::InvalidCredentials => {
                            "Wrong user name or password.".to_string()
                        }
                        SignInResult::Unreachable => "Couldn't reach the server.".to_string(),
                        SignInResult::Failed(reason) => reason,
                        SignInResult::Success(..) => unreachable!(),
                    });
                    Task::none()
                }
            },
            // On success the app leaves this screen when the session's account changes.
            Message::Saved(Ok(())) => Task::none(),
            Message::Saved(Err(error)) => {
                self.fail(error);
                Task::none()
            }
            Message::Back => {
                self.error = None;
                self.busy = false;
                self.step = match std::mem::replace(
                    &mut self.step,
                    Step::Address {
                        input: String::new(),
                    },
                ) {
                    Step::QuickConnect { server, .. } => Step::Credentials {
                        server,
                        quick_connect: true,
                        user: String::new(),
                        password: Secret::default(),
                    },
                    Step::Credentials { server, .. } => Step::Address { input: server.url },
                    address => address,
                };
                Task::none()
            }
            Message::UseLocalFiles => Task::none(),
        }
    }

    fn start(&mut self) {
        self.busy = true;
        self.error = None;
    }

    /// Shows `error`; a failed Quick Connect returns to the password form.
    fn fail(&mut self, error: String) {
        self.busy = false;
        self.error = Some(error);
        if let Step::QuickConnect { server, .. } = &self.step {
            self.step = Step::Credentials {
                server: server.clone(),
                quick_connect: true,
                user: String::new(),
                password: Secret::default(),
            };
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let idle = !self.busy;
        let form: Element<'_, Message> = match &self.step {
            Step::Address { input } => column![
                text("Connect to your Jellyfin server"),
                text_input("Server address", input)
                    .on_input_maybe(idle.then_some(Message::AddressChanged))
                    .on_submit_maybe(idle.then_some(Message::FindServer))
                    .padding(8),
                row![
                    button(text("Continue"))
                        .on_press_maybe(idle.then_some(Message::FindServer))
                        .style(button::primary),
                    button(text("Use local files only"))
                        .on_press_maybe(idle.then_some(Message::UseLocalFiles))
                        .style(button::secondary),
                ]
                .spacing(8),
            ]
            .spacing(12)
            .into(),
            Step::Credentials {
                server,
                quick_connect,
                user,
                password,
            } => {
                let mut actions = row![
                    button(text("Back"))
                        .on_press_maybe(idle.then_some(Message::Back))
                        .style(button::secondary),
                    button(text("Sign in"))
                        .on_press_maybe(idle.then_some(Message::SignIn))
                        .style(button::primary),
                ]
                .spacing(8);
                if *quick_connect {
                    actions = actions.push(
                        button(text("Use Quick Connect"))
                            .on_press_maybe(idle.then_some(Message::StartQuickConnect))
                            .style(button::secondary),
                    );
                }
                column![
                    text(format!("Sign in to {}", server.name)),
                    text_input("User name", user)
                        .on_input_maybe(idle.then_some(Message::UserChanged))
                        .on_submit_maybe(idle.then_some(Message::SignIn))
                        .padding(8),
                    text_input("Password", password.expose())
                        .secure(true)
                        .on_input_maybe(
                            idle.then_some(|value| Message::PasswordChanged(Secret::new(value))),
                        )
                        .on_submit_maybe(idle.then_some(Message::SignIn))
                        .padding(8),
                    actions,
                ]
                .spacing(12)
                .into()
            }
            Step::QuickConnect { server, code, .. } => column![
                text(format!("Quick Connect to {}", server.name)),
                match code {
                    Some(code) => column![
                        text("Approve this code from a signed-in Jellyfin app:"),
                        text(code.clone()).size(32),
                    ]
                    .spacing(8),
                    None => column![text("Getting a code…")],
                },
                button(text("Cancel"))
                    .on_press_maybe(idle.then_some(Message::Back))
                    .style(button::secondary),
            ]
            .spacing(12)
            .into(),
        };

        let mut content = column![text("Lira").size(32), form].spacing(24);
        if let Some(error) = &self.error {
            content = content.push(text(error).style(text::danger));
        }
        center(container(content).max_width(420).padding(24)).into()
    }
}
