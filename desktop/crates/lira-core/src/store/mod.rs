pub mod accounts;
pub mod downloads;
pub mod history;
pub mod library;
pub mod library_write;
pub mod local;
pub mod local_playlists;
pub mod queue;
pub mod search;
pub mod settings;

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use rusqlite::Connection;
use rusqlite_migration::{M, Migrations};
use tokio::sync::watch;

use crate::model::AccountId;

/// Groups of data whose changes screens subscribe to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Topic {
    Library,
    Downloads,
    Queue,
    Settings,
}

impl Topic {
    const ALL: [Topic; 4] = [
        Topic::Library,
        Topic::Downloads,
        Topic::Queue,
        Topic::Settings,
    ];

    fn index(self) -> usize {
        self as usize
    }
}

#[derive(thiserror::Error, Debug)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("migration failed: {0}")]
    Migration(#[from] rusqlite_migration::Error),
    #[error("database task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

fn migrations() -> Migrations<'static> {
    Migrations::new(vec![
        M::up(include_str!("migrations/001_init.sql")),
        M::up(include_str!("migrations/002_local.sql")),
    ])
}

/// SQLite-backed storage shared by every service; cheap to clone.
#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
    topics: Arc<[watch::Sender<u64>; 4]>,
    local: Arc<OnceLock<AccountId>>,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self, StoreError> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self, StoreError> {
        // journal_mode returns a row, so it cannot go through execute.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        migrations().to_latest(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            topics: Arc::new(Topic::ALL.map(|_| watch::channel(0).0)),
            local: Arc::default(),
        })
    }

    /// Runs `f` on the blocking pool with exclusive use of the connection.
    pub async fn call<T, F>(&self, f: F) -> Result<T, StoreError>
    where
        F: FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let mut conn = conn.lock().unwrap_or_else(|e| e.into_inner());
            f(&mut conn)
        })
        .await?
        .map_err(StoreError::from)
    }

    /// The fixed account that owns local files, playlists and favourites.
    pub async fn local_account(&self) -> Result<AccountId, StoreError> {
        if let Some(&id) = self.local.get() {
            return Ok(id);
        }
        let id = self
            .call(|c| {
                c.query_row("SELECT id FROM accounts WHERE kind = 'local'", [], |r| {
                    r.get(0)
                })
            })
            .await?;
        Ok(*self.local.get_or_init(|| id))
    }

    /// Generation counter of `topic`; changes whenever it is bumped.
    pub fn changes(&self, topic: Topic) -> watch::Receiver<u64> {
        self.topics[topic.index()].subscribe()
    }

    pub fn bump(&self, topic: Topic) {
        self.topics[topic.index()].send_modify(|n| *n += 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AccountId, AccountKind, Session};

    const ACCOUNT_TABLES: [&str; 10] = [
        "artists",
        "albums",
        "album_artists",
        "tracks",
        "playlists",
        "playlist_items",
        "sync_state",
        "download_collections",
        "downloads",
        "pending_plays",
    ];

    fn session(url: &str, name: &str) -> Session {
        Session {
            server_id: "srv".into(),
            server_url: url.into(),
            server_name: "Home".into(),
            user_id: "u1".into(),
            user_name: name.into(),
        }
    }

    async fn store_with_account() -> (Store, AccountId) {
        let store = Store::open_in_memory().unwrap();
        let id = store
            .upsert_account(AccountKind::Jellyfin, &session("http://h", "Ann"))
            .await
            .unwrap();
        (store, id)
    }

    async fn fts_hits(store: &Store, fts: &str, term: &str) -> Vec<i64> {
        let sql = format!("SELECT rowid FROM {fts} WHERE {fts} MATCH ?1 ORDER BY rowid");
        let term = term.to_owned();
        store
            .call(move |c| c.prepare(&sql)?.query_map([&term], |r| r.get(0))?.collect())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn migration_applies_on_fresh_db() {
        let store = Store::open_in_memory().unwrap();
        let (tables, fk): (i64, i64) = store
            .call(|c| {
                let t = c.query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN ('accounts','tracks','tracks_fts','settings')",
                    [],
                    |r| r.get(0),
                )?;
                let fk = c.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?;
                Ok((t, fk))
            })
            .await
            .unwrap();
        assert_eq!(tables, 4);
        assert_eq!(fk, 1);
    }

    #[tokio::test]
    async fn deleting_an_account_removes_every_row_it_owns() {
        let (store, id) = store_with_account().await;
        store
            .call(move |c| {
                c.execute_batch(&format!(
                    "INSERT INTO artists (account_id, id, name, sort_name, is_favorite) VALUES ({id}, 'a', 'A', 'a', 0);
                     INSERT INTO albums (account_id, id, name, sort_name, artist_name, is_favorite) VALUES ({id}, 'b', 'B', 'b', 'A', 0);
                     INSERT INTO album_artists VALUES ({id}, 'b', 'a', 0);
                     INSERT INTO tracks (account_id, id, name, artist_names, is_favorite) VALUES ({id}, 't', 'T', 'A', 0);
                     INSERT INTO playlists (account_id, id, name, sort_name) VALUES ({id}, 'p', 'P', 'p');
                     INSERT INTO playlist_items VALUES ({id}, 'p', 0, 't', {id});
                     INSERT INTO sync_state VALUES ({id}, 1, 1);
                     INSERT INTO download_collections VALUES ({id}, 'album', 'b', 1);
                     INSERT INTO downloads (account_id, track_id, state) VALUES ({id}, 't', 'done');
                     INSERT INTO pending_plays (account_id, track_id, played_at) VALUES ({id}, 't', 1);"
                ))
            })
            .await
            .unwrap();
        for table in ACCOUNT_TABLES {
            let n: i64 = store
                .call(move |c| {
                    c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                })
                .await
                .unwrap();
            assert_eq!(n, 1, "{table} not seeded");
        }

        store.delete_account(id).await.unwrap();

        for table in ACCOUNT_TABLES {
            let n: i64 = store
                .call(move |c| {
                    c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                })
                .await
                .unwrap();
            assert_eq!(n, 0, "{table} kept rows");
        }
        assert!(store.account(id).await.unwrap().is_none());
        let local = store.local_account().await.unwrap();
        assert!(store.account(local).await.unwrap().is_some());
        assert!(fts_hits(&store, "tracks_fts", "T").await.is_empty());
    }

    #[tokio::test]
    async fn track_upsert_keeps_fts_in_step() {
        let (store, id) = store_with_account().await;
        let upsert = move |name: &'static str| {
            let store = store.clone();
            async move {
                store
                    .call(move |c| {
                        c.execute(
                            "INSERT INTO tracks (account_id, id, name, artist_names, is_favorite)
                             VALUES (?1, 't', ?2, 'Artist', 0)
                             ON CONFLICT (account_id, id) DO UPDATE SET name = excluded.name",
                            (id, name),
                        )
                        .map(|_| ())
                    })
                    .await
                    .unwrap();
                store
            }
        };
        let store = upsert("oldname").await;
        assert_eq!(fts_hits(&store, "tracks_fts", "oldname").await.len(), 1);
        let store = upsert("newname").await;
        assert!(fts_hits(&store, "tracks_fts", "oldname").await.is_empty());
        assert_eq!(fts_hits(&store, "tracks_fts", "newname").await.len(), 1);
    }

    #[tokio::test]
    async fn fts_survives_delete_and_vacuum() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("lira.db")).unwrap();
        let id = store
            .upsert_account(AccountKind::Jellyfin, &session("http://h", "Ann"))
            .await
            .unwrap();
        store
            .call(move |c| {
                for (i, name) in ["alpha", "bravo", "charlie"].iter().enumerate() {
                    c.execute(
                        "INSERT INTO tracks (account_id, id, name, artist_names, is_favorite) VALUES (?1, ?2, ?3, 'x', 0)",
                        (id, i.to_string(), name),
                    )?;
                }
                c.execute("DELETE FROM tracks WHERE id = '0'", [])?;
                c.execute_batch("VACUUM")
            })
            .await
            .unwrap();
        for name in ["bravo", "charlie"] {
            let n = name.to_owned();
            let rows: i64 = store
                .call(move |c| {
                    c.query_row(
                        "SELECT count(*) FROM tracks t JOIN tracks_fts f ON f.rowid = t.pk
                         WHERE tracks_fts MATCH ?1 AND t.name = ?1",
                        [&n],
                        |r| r.get(0),
                    )
                })
                .await
                .unwrap();
            assert_eq!(rows, 1, "{name}");
        }
        assert!(fts_hits(&store, "tracks_fts", "alpha").await.is_empty());
    }

    #[tokio::test]
    async fn a_version_1_database_migrates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lira.db");
        {
            let mut conn = Connection::open(&path).unwrap();
            Migrations::new(vec![M::up(include_str!("migrations/001_init.sql"))])
                .to_latest(&mut conn)
                .unwrap();
            conn.execute_batch(
                "INSERT INTO accounts (id, kind, server_id, server_url, server_name, user_id, user_name)
                   VALUES (1, 'jellyfin', 'srv', 'http://h', 'Home', 'u1', 'Ann');
                 INSERT INTO playlists (account_id, id, name, sort_name) VALUES (1, 'p', 'P', 'p');
                 INSERT INTO playlist_items VALUES (1, 'p', 0, 't'), (1, 'p', 1, 'u');
                 INSERT INTO queue_state VALUES (1, '[]', 0);",
            )
            .unwrap();
        }

        let store = Store::open(&path).unwrap();

        let local = store.local_account().await.unwrap();
        let row = store.account(local).await.unwrap().unwrap();
        assert_eq!(
            (row.kind, row.server_name.as_str()),
            (AccountKind::Local, "Local files")
        );
        let (items, sourced, queues): (i64, i64, i64) = store
            .call(|c| {
                c.query_row(
                    "SELECT (SELECT count(*) FROM playlist_items),
                            (SELECT count(*) FROM playlist_items WHERE item_account_id = account_id),
                            (SELECT count(*) FROM queue_state)",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
            })
            .await
            .unwrap();
        assert_eq!((items, sourced, queues), (2, 2, 0));
    }

    #[tokio::test]
    async fn device_id_is_stable() {
        let store = Store::open_in_memory().unwrap();
        let a = store.device_id().await.unwrap();
        assert_eq!(a, store.device_id().await.unwrap());
        assert!(uuid::Uuid::parse_str(&a).is_ok());
    }

    #[tokio::test]
    async fn accounts_upsert_update_and_settings() {
        let (store, id) = store_with_account().await;
        let again = store
            .upsert_account(AccountKind::Jellyfin, &session("http://h2", "Ann2"))
            .await
            .unwrap();
        assert_eq!(id, again);
        store.update_server_url(id, "http://h3").await.unwrap();
        let row = store.account(id).await.unwrap().unwrap();
        assert_eq!(
            (row.server_url.as_str(), row.user_name.as_str()),
            ("http://h3", "Ann2")
        );

        let mut rx = store.changes(Topic::Settings);
        assert_eq!(store.get_setting("k").await.unwrap(), None);
        store.set_setting("k", "v").await.unwrap();
        store.set_setting("k", "w").await.unwrap();
        assert_eq!(store.get_setting("k").await.unwrap().as_deref(), Some("w"));
        assert!(rx.has_changed().unwrap());
        assert_eq!(*rx.borrow_and_update(), 2);
    }
}
