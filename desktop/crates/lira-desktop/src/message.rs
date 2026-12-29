use lira_core::model::Account;

use crate::app::Section;
use crate::screen::{account, signin};

/// Everything the app reacts to. Each screen's messages arrive wrapped in its own variant.
#[derive(Debug, Clone)]
pub enum Message {
    Restored(Result<Option<Account>, String>),
    AccountChanged(Option<Account>),
    Navigate(Section),
    Quit,
    DismissNotice,
    SignIn(signin::Message),
    Account(account::Message),
}
