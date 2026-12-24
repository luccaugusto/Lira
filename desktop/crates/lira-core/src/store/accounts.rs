use rusqlite::OptionalExtension;

use super::{Store, StoreError, Topic};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    pub id: i64,
    pub kind: String,
    pub server_id: String,
    pub server_url: String,
    pub server_name: String,
    pub user_id: String,
    pub user_name: String,
}

impl Store {
    /// Inserts the account or refreshes its server url and names; returns its id.
    pub async fn upsert_account(
        &self,
        kind: &str,
        server_id: &str,
        server_url: &str,
        server_name: &str,
        user_id: &str,
        user_name: &str,
    ) -> Result<i64, StoreError> {
        let p = [kind, server_id, server_url, server_name, user_id, user_name].map(str::to_owned);
        self.call(move |conn| {
            conn.query_row(
                "INSERT INTO accounts (kind, server_id, server_url, server_name, user_id, user_name)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (kind, server_id, user_id) DO UPDATE SET
                   server_url = excluded.server_url,
                   server_name = excluded.server_name,
                   user_name = excluded.user_name
                 RETURNING id",
                rusqlite::params_from_iter(p.iter()),
                |r| r.get(0),
            )
        })
        .await
    }

    pub async fn account(&self, id: i64) -> Result<Option<AccountRow>, StoreError> {
        self.call(move |conn| {
            conn.query_row(
                "SELECT id, kind, server_id, server_url, server_name, user_id, user_name
                 FROM accounts WHERE id = ?1",
                [id],
                |r| {
                    Ok(AccountRow {
                        id: r.get(0)?,
                        kind: r.get(1)?,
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
    pub async fn delete_account(&self, id: i64) -> Result<(), StoreError> {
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

    pub async fn update_server_url(&self, id: i64, url: &str) -> Result<(), StoreError> {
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
