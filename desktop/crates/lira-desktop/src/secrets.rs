//! Access tokens in the desktop keyring (Secret Service), or in a 0600 JSON file when no
//! Secret Service provider is running.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Context;
use lira_core::model::AccountId;
use lira_core::platform::SecretStore;

const SERVICE: &str = "lira";

pub struct Secrets {
    backend: Backend,
}

enum Backend {
    Keyring,
    File { path: PathBuf, lock: Mutex<()> },
}

impl Secrets {
    /// Uses the keyring when a Secret Service answers, else `data_dir/secrets.json`.
    pub fn new(data_dir: &Path) -> Self {
        let probe = off_runtime(|| keyring::Entry::new(SERVICE, "probe")?.get_password());
        let backend = match probe {
            Err(keyring::Error::PlatformFailure(error)) => {
                tracing::warn!("no Secret Service ({error}); storing tokens in a file");
                Backend::File {
                    path: data_dir.join("secrets.json"),
                    lock: Mutex::new(()),
                }
            }
            _ => Backend::Keyring,
        };
        Self { backend }
    }
}

impl SecretStore for Secrets {
    fn load(&self, account: AccountId) -> anyhow::Result<Option<String>> {
        match &self.backend {
            Backend::Keyring => match off_runtime(|| entry(account)?.get_password()) {
                Ok(token) => Ok(Some(token)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(error) => Err(error.into()),
            },
            Backend::File { path, lock } => {
                let _guard = lock.lock().unwrap();
                Ok(read_file(path)?.remove(&account.to_string()))
            }
        }
    }

    fn save(&self, account: AccountId, token: &str) -> anyhow::Result<()> {
        match &self.backend {
            Backend::Keyring => Ok(off_runtime(|| entry(account)?.set_password(token))?),
            Backend::File { path, lock } => {
                let _guard = lock.lock().unwrap();
                let mut tokens = read_file(path)?;
                tokens.insert(account.to_string(), token.to_string());
                write_file(path, &tokens)
            }
        }
    }

    fn clear(&self, account: AccountId) -> anyhow::Result<()> {
        match &self.backend {
            Backend::Keyring => match off_runtime(|| entry(account)?.delete_credential()) {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(error) => Err(error.into()),
            },
            Backend::File { path, lock } => {
                let _guard = lock.lock().unwrap();
                let mut tokens = read_file(path)?;
                if tokens.remove(&account.to_string()).is_some() {
                    write_file(path, &tokens)?;
                }
                Ok(())
            }
        }
    }

    fn is_fallback(&self) -> bool {
        matches!(self.backend, Backend::File { .. })
    }
}

fn entry(account: AccountId) -> keyring::Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, &account.to_string())
}

/// Runs `f` on a fresh thread: keyring's blocking calls start their own tokio runtime, which
/// panics when called from inside another one.
fn off_runtime<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| scope.spawn(f).join().expect("keyring call panicked"))
}

fn read_file(path: &Path) -> anyhow::Result<BTreeMap<String, String>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("reading {path:?}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(error).with_context(|| format!("reading {path:?}")),
    }
}

/// Replaces the file atomically, never letting it exist with wider permissions than 0600.
fn write_file(path: &Path, tokens: &BTreeMap<String, String>) -> anyhow::Result<()> {
    let temp = path.with_extension("json.tmp");
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temp)
        .with_context(|| format!("writing {temp:?}"))?;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(&serde_json::to_vec(tokens)?)?;
    file.sync_all()?;
    fs::rename(&temp, path).with_context(|| format!("writing {path:?}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_secrets(dir: &Path) -> Secrets {
        Secrets {
            backend: Backend::File {
                path: dir.join("secrets.json"),
                lock: Mutex::new(()),
            },
        }
    }

    #[test]
    fn file_fallback_round_trips_with_private_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = file_secrets(dir.path());
        assert!(secrets.is_fallback());
        assert_eq!(secrets.load(1).unwrap(), None);

        secrets.save(1, "a").unwrap();
        secrets.save(2, "b").unwrap();
        assert_eq!(secrets.load(1).unwrap().as_deref(), Some("a"));
        let mode = fs::metadata(dir.path().join("secrets.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);

        secrets.clear(1).unwrap();
        assert_eq!(secrets.load(1).unwrap(), None);
        assert_eq!(secrets.load(2).unwrap().as_deref(), Some("b"));
    }
}
