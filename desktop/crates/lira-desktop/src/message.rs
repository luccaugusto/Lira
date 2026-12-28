use lira_core::model::Account;

use lira_core::sync::SyncStatus;

use crate::app::Section;
use crate::content;
use crate::screen::{account, signin};

/// Everything the app reacts to. Each screen's messages arrive wrapped in its own variant.
#[derive(Debug, Clone)]
pub enum Message {
    Restored(Result<Option<Account>, String>),
    AccountChanged(Option<Account>),
    Navigate(Section),
    Back,
    SearchInput(String),
    FocusSearch,
    SyncNow,
    SyncStatus(SyncStatus),
    DismissSyncError,
    /// A message of the content entry `.0`; it may be gone by the time one arrives.
    Content(u64, content::Message),
    Quit,
    DismissNotice,
    SignIn(signin::Message),
    Account(account::Message),
}
