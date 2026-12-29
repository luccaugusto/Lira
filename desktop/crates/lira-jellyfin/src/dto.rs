use lira_core::model::Secret;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PublicSystemInfo {
    pub id: Option<String>,
    pub server_name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct UserDto {
    pub id: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct AuthenticationResult {
    pub user: Option<UserDto>,
    pub access_token: Option<String>,
    pub server_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct QuickConnectResult {
    pub secret: Secret,
    pub code: String,
    #[serde(default)]
    pub authenticated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct AuthenticateByName<'a> {
    pub username: &'a str,
    pub pw: &'a str,
}

impl std::fmt::Debug for AuthenticateByName<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthenticateByName")
            .field("username", &self.username)
            .field("pw", &format_args!("[redacted]"))
            .finish()
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct QuickConnectDto<'a> {
    pub secret: &'a Secret,
}
