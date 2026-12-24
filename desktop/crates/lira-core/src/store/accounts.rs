use rusqlite::OptionalExtension;

use super::{Store, StoreError, Topic};
use crate::model::{Account, AccountId, AccountKind, Session};

impl Store {
    /// Inserts the account or refreshes its server url and names; returns its id.
    pub async fn upsert_account(
        &self,
        kind: AccountKind,
        session: &Session,
    ) -> Result<AccountId, StoreError> {
        let session = session.clone();
        self.call(move |conn| {
            conn.query_row(
                "INSERT INTO accounts (kind, server_id, server_url, server_name, user_id, user_name)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (kind, server_id, user_id) DO UPDATE SET
                   server_url = excluded.server_url,
                   server_name = excluded.server_name,
                   user_name = excluded.user_name
                 RETURNING id",
                (
                    kind.as_str(),
                    &session.server_id,
                    &session.server_url,
                    &session.server_name,
                    &session.user_id,
                    &session.user_name,
                ),
                |r| r.get(0),
            )
        })
        .await
    }

    pub async fn account(&self, id: AccountId) -> Result<Option<Account>, StoreError> {
        self.call(move |conn| {
            conn.query_row(
                "SELECT id, kind, server_id, server_url, server_name, user_id, user_name
                 FROM accounts WHERE id = ?1",
                [id],
                |r| {
                    let kind: String = r.get(1)?;
                    Ok(Account {
                        id: r.get(0)?,
                        kind: AccountKind::from_str(&kind).ok_or_else(|| {
                            rusqlite::Error::FromSqlConversionFailure(
                                1,
                                rusqlite::types::Type::Text,
                                format!("unknown account kind {kind}").into(),
                            )
                        })?,
                        server_id: r.get(2)?,
                        server_url: r.get(3)?,
                        server_name: r.get(4)?,
                        user_id: r.get(5)?,
                        user_name: r.get(6)?,
                    })
                },
            )
            .optional()
        })
        .await
    }

    /// Removes the account and, by cascade, every row it owns.
    pub async fn delete_account(&self, id: AccountId) -> Result<(), StoreError> {
        self.call(move |conn| {
            conn.execute("DELETE FROM accounts WHERE id = ?1", [id])
                .map(|_| ())
        })
        .await?;
        for topic in [Topic::Library, Topic::Downloads, Topic::Queue] {
            self.bump(topic);
        }
        Ok(())
    }

    pub async fn update_server_url(&self, id: AccountId, url: &str) -> Result<(), StoreError> {
        let url = url.to_owned();
        self.call(move |conn| {
            conn.execute(
                "UPDATE accounts SET server_url = ?1 WHERE id = ?2",
                (&url, id),
            )
            .map(|_| ())
        })
        .await
    }
}
