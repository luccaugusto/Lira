use rusqlite::OptionalExtension;

use super::{Store, StoreError, Topic};

const DEVICE_ID_KEY: &str = "device_id";

impl Store {
    pub async fn get_setting(&self, key: &str) -> Result<Option<String>, StoreError> {
        let key = key.to_owned();
        self.call(move |conn| {
            conn.query_row("SELECT value FROM settings WHERE key = ?1", [&key], |r| {
                r.get(0)
            })
            .optional()
        })
        .await
    }

    pub async fn set_setting(&self, key: &str, value: &str) -> Result<(), StoreError> {
        let (key, value) = (key.to_owned(), value.to_owned());
        self.call(move |conn| {
            conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                [&key, &value],
            )
            .map(|_| ())
        })
        .await?;
        self.bump(Topic::Settings);
        Ok(())
    }

    pub async fn delete_setting(&self, key: &str) -> Result<(), StoreError> {
        let key = key.to_owned();
        self.call(move |conn| {
            conn.execute("DELETE FROM settings WHERE key = ?1", [&key])
                .map(|_| ())
        })
        .await?;
        self.bump(Topic::Settings);
        Ok(())
    }

    /// Stable per-installation id; generated and stored on first call.
    pub async fn device_id(&self) -> Result<String, StoreError> {
        self.call(|conn| {
            let tx = conn.transaction()?;
            let existing = tx
                .query_row(
                    "SELECT value FROM settings WHERE key = ?1",
                    [DEVICE_ID_KEY],
                    |r| r.get::<_, String>(0),
                )
                .optional()?;
            let id = match existing {
                Some(id) => id,
                None => {
                    let id = uuid::Uuid::new_v4().to_string();
                    tx.execute(
                        "INSERT INTO settings (key, value) VALUES (?1, ?2)",
                        [DEVICE_ID_KEY, &id],
                    )?;
                    id
                }
            };
            tx.commit()?;
            Ok(id)
        })
        .await
    }
}
