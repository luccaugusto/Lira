use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::downloads::quality::DownloadQuality;
use crate::model::AccountId;

const PART: &str = ".part";
const COVERS: &str = "covers";

/// Where downloaded songs and their cover art are stored: one folder per account under the
/// root (`~/.local/share/lira/downloads` in the app). A song's file is named after the song and
/// its quality; while it downloads, it has a `.part` suffix.
#[derive(Debug, Clone)]
pub struct DownloadStorage {
    root: PathBuf,
}

impl DownloadStorage {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn account_dir(&self, account: AccountId) -> PathBuf {
        self.root.join(account.to_string())
    }

    pub fn covers_dir(&self, account: AccountId) -> PathBuf {
        self.account_dir(account).join(COVERS)
    }

    pub fn song_file(
        &self,
        account: AccountId,
        track_id: &str,
        quality: DownloadQuality,
    ) -> PathBuf {
        self.account_dir(account)
            .join(format!("{}.{}", safe(track_id), quality.file_extension()))
    }

    pub fn part_file(song: &Path) -> PathBuf {
        let mut name = song.file_name().unwrap_or_default().to_os_string();
        name.push(PART);
        song.with_file_name(name)
    }

    pub fn cover_file(&self, account: AccountId, item_id: &str, tag: &str) -> PathBuf {
        self.covers_dir(account)
            .join(Self::cover_name(item_id, tag))
    }

    /// Song files and leftover parts in the account's folder.
    pub fn song_files(&self, account: AccountId) -> Vec<PathBuf> {
        files_in(&self.account_dir(account))
    }

    pub fn cover_files(&self, account: AccountId) -> Vec<PathBuf> {
        files_in(&self.covers_dir(account))
    }

    pub fn delete_account(&self, account: AccountId) -> io::Result<()> {
        remove_dir_if_present(&self.account_dir(account))
    }

    /// Deletes the folders of every account not in `keep`.
    pub fn delete_accounts_except(&self, keep: &HashSet<AccountId>) {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let known = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<AccountId>().ok())
                .is_some_and(|id| keep.contains(&id));
            if !known && path.is_dir() {
                let _ = std::fs::remove_dir_all(&path);
            }
        }
    }

    /// Space left for downloads on the disk that holds them.
    pub fn free_bytes(&self) -> io::Result<u64> {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        std::fs::create_dir_all(&self.root)?;
        let path = CString::new(self.root.as_os_str().as_bytes()).map_err(io::Error::other)?;
        let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: `path` is a valid NUL-terminated string and `stat` is writable for one statvfs.
        if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: statvfs returned 0, so it filled `stat`.
        let stat = unsafe { stat.assume_init() };
        #[allow(
            clippy::unnecessary_cast,
            reason = "the field types differ between targets"
        )]
        let free = stat.f_bavail as u64 * stat.f_frsize as u64;
        Ok(free)
    }

    /// The song a file in an account's folder belongs to.
    pub fn track_id_of(file: &Path) -> Option<String> {
        let name = file.file_name()?.to_str()?;
        Some(name.split('.').next().unwrap_or(name).to_owned())
    }

    pub fn cover_name(item_id: &str, tag: &str) -> String {
        format!("{}-{}.jpg", safe(item_id), safe(tag))
    }
}

/// Ids come from the server, so they must not be able to name another folder.
fn safe(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .collect()
}

fn remove_dir_if_present(dir: &Path) -> io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// The covers downloaded for the signed-in account, so covers show without the server and
/// without disk reads.
#[derive(Debug)]
pub struct LocalCovers {
    storage: DownloadStorage,
    state: Mutex<Option<(AccountId, HashSet<String>)>>,
}

impl LocalCovers {
    pub fn new(storage: DownloadStorage) -> Self {
        Self {
            storage,
            state: Mutex::new(None),
        }
    }

    /// Reads which covers `account` has on disk. Blocks on the file system.
    pub fn load(&self, account: AccountId) {
        let names = self
            .storage
            .cover_files(account)
            .iter()
            .filter_map(|f| f.file_name()?.to_str().map(str::to_owned))
            .collect();
        *self.lock() = Some((account, names));
    }

    pub fn clear(&self) {
        *self.lock() = None;
    }

    pub fn added(&self, account: AccountId, item_id: &str, tag: &str) {
        self.change(account, |names| {
            names.insert(DownloadStorage::cover_name(item_id, tag));
        });
    }

    pub fn removed(&self, account: AccountId, name: &str) {
        self.change(account, |names| {
            names.remove(name);
        });
    }

    /// The downloaded cover's file, or `None` when there is none.
    pub fn file(&self, item_id: &str, tag: &str) -> Option<PathBuf> {
        let state = self.lock();
        let (account, names) = state.as_ref()?;
        names
            .contains(&DownloadStorage::cover_name(item_id, tag))
            .then(|| self.storage.cover_file(*account, item_id, tag))
    }

    fn change(&self, account: AccountId, f: impl FnOnce(&mut HashSet<String>)) {
        if let Some((current, names)) = self.lock().as_mut()
            && *current == account
        {
            f(names);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<(AccountId, HashSet<String>)>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_follow_the_account_and_quality() {
        let storage = DownloadStorage::new("/data/downloads");
        let song = storage.song_file(7, "abc123", DownloadQuality::Opus192);
        assert_eq!(song, PathBuf::from("/data/downloads/7/abc123.opus192"));
        assert_eq!(
            DownloadStorage::part_file(&song),
            PathBuf::from("/data/downloads/7/abc123.opus192.part")
        );
        assert_eq!(
            storage.cover_file(7, "item", "tag"),
            PathBuf::from("/data/downloads/7/covers/item-tag.jpg")
        );
        assert_eq!(
            DownloadStorage::track_id_of(&DownloadStorage::part_file(&song)).as_deref(),
            Some("abc123")
        );
    }

    #[test]
    fn ids_cannot_name_another_folder() {
        let storage = DownloadStorage::new("/d");
        assert_eq!(
            storage.song_file(1, "../x", DownloadQuality::Original),
            PathBuf::from("/d/1/___x.orig")
        );
    }

    #[test]
    fn deleting_other_accounts_keeps_the_known_ones() {
        let dir = tempfile::tempdir().unwrap();
        let storage = DownloadStorage::new(dir.path());
        for account in [1, 2] {
            std::fs::create_dir_all(storage.covers_dir(account)).unwrap();
        }
        storage.delete_accounts_except(&HashSet::from([1]));
        assert!(storage.account_dir(1).exists());
        assert!(!storage.account_dir(2).exists());
        storage.delete_account(1).unwrap();
        storage.delete_account(1).unwrap();
        assert!(!storage.account_dir(1).exists());
        assert!(storage.free_bytes().unwrap() > 0);
    }
}
