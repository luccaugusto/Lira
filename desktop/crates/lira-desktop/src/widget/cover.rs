//! Cover images on screen: the [`cover`] view and [`Covers`], the covers one screen shows.
//!
//! A screen keeps a [`Covers`], calls [`Covers::show`] from `update` with the keys of the items
//! in view whenever they change, maps the returned task to one of its messages and hands that
//! message's [`Loaded`] to [`Covers::loaded`]. Its `view` reads handles with [`Covers::get`].

use std::collections::{HashMap, HashSet};

use iced::task;
use iced::widget::image::Handle;
use iced::widget::{Space, container, image};
use iced::{ContentFit, Element, Task, Theme, border};

use crate::covers::{CoverCache, CoverKey};

/// A cover finished loading; `None` when there is none to show.
#[derive(Debug, Clone)]
pub struct Loaded {
    key: CoverKey,
    handle: Option<Handle>,
}

#[derive(Default)]
pub struct Covers {
    shown: HashMap<CoverKey, Option<Handle>>,
    /// Dropping a handle cancels its load.
    loading: HashMap<CoverKey, task::Handle>,
    /// Every key is a local cover's, whatever it says.
    local: bool,
}

impl Covers {
    /// The covers of a screen that shows only local songs, albums and artists.
    pub fn local() -> Self {
        Self {
            local: true,
            ..Self::default()
        }
    }

    fn key(&self, mut key: CoverKey) -> CoverKey {
        key.local |= self.local;
        key
    }

    /// Makes `keys` the covers this screen shows: covers already in memory are ready at once,
    /// the others load in the returned task, and loads of covers no longer wanted stop.
    pub fn show(
        &mut self,
        keys: impl IntoIterator<Item = CoverKey>,
        cache: &CoverCache,
    ) -> Task<Loaded> {
        let wanted: HashSet<CoverKey> = keys.into_iter().map(|key| self.key(key)).collect();
        self.shown.retain(|key, _| wanted.contains(key));
        self.loading.retain(|key, _| wanted.contains(key));

        let mut loads = Vec::new();
        for key in wanted {
            if self.shown.contains_key(&key) || self.loading.contains_key(&key) {
                continue;
            }
            if let Some(handle) = cache.cached(&key) {
                self.shown.insert(key, Some(handle));
                continue;
            }
            let cache = cache.clone();
            let load_key = key.clone();
            let (load, handle) = Task::future(async move {
                let handle = cache.load(load_key.clone()).await;
                Loaded {
                    key: load_key,
                    handle,
                }
            })
            .abortable();
            self.loading.insert(key, handle.abort_on_drop());
            loads.push(load);
        }
        Task::batch(loads)
    }

    pub fn loaded(&mut self, loaded: Loaded) {
        if self.loading.remove(&loaded.key).is_some() {
            self.shown.insert(loaded.key, loaded.handle);
        }
    }

    pub fn get(&self, key: &CoverKey) -> Option<&Handle> {
        match self.local && !key.local {
            true => self.shown.get(&self.key(key.clone()))?.as_ref(),
            false => self.shown.get(key)?.as_ref(),
        }
    }
}

/// A square cover `size` pixels wide drawn at `opacity`, or a placeholder while there is none.
pub fn cover<'a, M: 'a>(handle: Option<&Handle>, size: f32, opacity: f32) -> Element<'a, M> {
    const RADIUS: f32 = 4.0;
    match handle {
        Some(handle) => image(handle.clone())
            .width(size)
            .height(size)
            .content_fit(ContentFit::Cover)
            .border_radius(RADIUS)
            .opacity(opacity)
            .into(),
        None => container(Space::new())
            .width(size)
            .height(size)
            .style(move |theme: &Theme| container::Style {
                background: Some(
                    theme
                        .extended_palette()
                        .background
                        .weak
                        .color
                        .scale_alpha(opacity)
                        .into(),
                ),
                border: border::rounded(RADIUS),
                ..container::Style::default()
            })
            .into(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::covers::CoverSource;

    struct Bytes;

    #[async_trait::async_trait]
    impl CoverSource for Bytes {
        async fn fetch(&self, _key: &CoverKey) -> anyhow::Result<Vec<u8>> {
            Ok(b"image".to_vec())
        }
    }

    fn key(item: &str) -> CoverKey {
        CoverKey::new(item, "t", 80)
    }

    fn loaded(item: &str) -> Loaded {
        Loaded {
            key: key(item),
            handle: Some(Handle::from_bytes(b"image".to_vec())),
        }
    }

    #[tokio::test]
    async fn covers_in_memory_show_at_once_and_others_load_once() {
        let dir = tempfile::tempdir().unwrap();
        let cache = CoverCache::new(dir.path(), Arc::new(Bytes), None);
        cache.load(key("a")).await;
        let mut covers = Covers::default();

        let _ = covers.show([key("a"), key("b")], &cache);
        assert!(covers.get(&key("a")).is_some());
        assert!(covers.get(&key("b")).is_none());
        assert!(covers.loading.contains_key(&key("b")));

        let _ = covers.show([key("a"), key("b")], &cache);
        assert_eq!(covers.loading.len(), 1);

        covers.loaded(loaded("b"));
        assert!(covers.get(&key("b")).is_some());
        assert!(covers.loading.is_empty());
    }

    #[test]
    fn covers_no_longer_wanted_are_dropped_and_their_loads_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let cache = CoverCache::new(dir.path(), Arc::new(Bytes), None);
        let mut covers = Covers::default();

        let _ = covers.show([key("a"), key("b")], &cache);
        covers.loaded(loaded("a"));
        let _ = covers.show([key("c")], &cache);

        assert!(covers.get(&key("a")).is_none());
        assert_eq!(covers.loading.keys().collect::<Vec<_>>(), vec![&key("c")]);
        covers.loaded(loaded("b"));
        assert!(covers.get(&key("b")).is_none());
    }

    #[test]
    fn a_cover_that_failed_to_load_shows_the_placeholder() {
        let dir = tempfile::tempdir().unwrap();
        let cache = CoverCache::new(dir.path(), Arc::new(Bytes), None);
        let mut covers = Covers::default();

        let _ = covers.show([key("a")], &cache);
        covers.loaded(Loaded {
            key: key("a"),
            handle: None,
        });
        assert!(covers.get(&key("a")).is_none());
        let _ = covers.show([key("a")], &cache);
        assert!(covers.loading.is_empty());
    }

    #[tokio::test]
    async fn a_local_screen_reads_its_covers_from_local_files_by_their_plain_keys() {
        let dir = tempfile::tempdir().unwrap();
        let cache = CoverCache::new(dir.path().join("covers"), Arc::new(Bytes), None);
        std::fs::create_dir_all(cache.local_dir()).unwrap();
        std::fs::write(cache.local_dir().join("t.jpg"), b"local").unwrap();
        let mut covers = Covers::local();

        let _ = covers.show([key("a")], &cache);
        assert!(covers.loading.contains_key(&CoverKey::local("a", "t", 80)));
        covers.loaded(Loaded {
            key: CoverKey::local("a", "t", 80),
            handle: Some(Handle::from_bytes(b"local".to_vec())),
        });
        assert!(covers.get(&key("a")).is_some());
    }
}
