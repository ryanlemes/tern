use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use super::{ConfigDraft, read};
use crate::routing::Router;

#[derive(PartialEq, Eq)]
struct Stamp {
    modified: Option<SystemTime>,
    length: u64,
}

impl Stamp {
    fn read(path: &Path) -> Option<Self> {
        fs::metadata(path)
            .ok()
            .map(|metadata| Self::from_metadata(&metadata))
    }

    fn from_metadata(metadata: &fs::Metadata) -> Self {
        Self {
            modified: metadata.modified().ok(),
            length: metadata.len(),
        }
    }
}

/// Retains the last valid configuration across file deletion and partial edits.
pub struct ConfigStore {
    path: PathBuf,
    active: Router,
    stamp: Option<Stamp>,
    loaded: bool,
    error: Option<String>,
}

impl ConfigStore {
    pub fn new(path: PathBuf) -> Self {
        let mut store = Self {
            path,
            active: Router::emergency(),
            stamp: None,
            loaded: false,
            error: None,
        };
        store.reload();
        store
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn active(&self) -> &Router {
        &self.active
    }

    pub fn loaded(&self) -> bool {
        self.loaded
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn refresh_if_changed(&mut self) {
        let stamp = Stamp::read(&self.path);
        if stamp != self.stamp {
            self.load(stamp);
        }
    }

    pub fn reload(&mut self) {
        self.load(Stamp::read(&self.path));
    }

    pub fn save_draft(&mut self, draft: &mut ConfigDraft) -> anyhow::Result<()> {
        let (router, metadata) = draft.save(&self.path)?;
        self.active = router;
        self.stamp = Some(Stamp::from_metadata(&metadata));
        self.loaded = true;
        self.error = None;
        Ok(())
    }

    fn load(&mut self, stamp: Option<Stamp>) {
        self.stamp = stamp;
        self.error = match read(&self.path) {
            Ok(router) => {
                self.active = router;
                self.loaded = true;
                None
            }
            Err(error) => Some(format!("{error:#}")),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::EXAMPLE;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "tern-reload-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn file(&self) -> PathBuf {
            self.0.join("config.toml")
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn missing_config_uses_fallback_then_recovers_when_created() {
        let temp = Temp::new();
        let mut config = ConfigStore::new(temp.file());
        assert_eq!(config.active().fallback(), "safari");
        assert!(!config.loaded());
        assert!(config.error().is_some());

        fs::write(temp.file(), EXAMPLE).unwrap();
        config.refresh_if_changed();
        assert!(config.active().rule_count() > 0);
        assert!(config.loaded());
        assert!(config.error().is_none());
    }

    #[test]
    fn invalid_reload_and_deletion_keep_last_valid_config() {
        let temp = Temp::new();
        fs::write(temp.file(), EXAMPLE).unwrap();
        let mut config = ConfigStore::new(temp.file());
        let rule_count = config.active().rule_count();

        fs::write(temp.file(), "invalid").unwrap();
        config.refresh_if_changed();
        assert_eq!(config.active().rule_count(), rule_count);
        assert!(config.error().is_some());

        fs::remove_file(temp.file()).unwrap();
        config.refresh_if_changed();
        assert_eq!(config.active().rule_count(), rule_count);

        let updated = EXAMPLE.replace("fallback = \"safari\"", "fallback = \"work\"");
        fs::write(temp.file(), updated).unwrap();
        config.refresh_if_changed();
        assert_eq!(config.active().fallback(), "work");
        assert!(config.error().is_none());
    }

    #[test]
    fn manual_reload_rechecks_an_unchanged_stamp() {
        let temp = Temp::new();
        fs::write(temp.file(), EXAMPLE).unwrap();
        let mut config = ConfigStore::new(temp.file());

        fs::write(temp.file(), "invalid").unwrap();
        // Simulate an edit with the same modification time and length.
        config.stamp = Stamp::read(config.path());
        config.refresh_if_changed();
        assert!(config.error().is_none());
        config.reload();
        assert!(config.error().is_some());
    }
}
