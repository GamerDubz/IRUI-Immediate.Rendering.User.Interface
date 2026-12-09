//! Remember app state between runs: settings, window layout, recent files.
//!
//! [`Store`] keeps one JSON file per key in the platform's config folder and
//! writes it atomically (temp file, flush, rename), so a crash mid-save
//! leaves the old file intact. A save whose content did not change since the
//! last load or save is skipped, so calling [`Store::save`] after every
//! `update` costs a serialisation and no disk write.
//!
//! ```no_run
//! use irui::persist::Store;
//! # #[derive(Default, serde::Serialize, serde::Deserialize)]
//! # struct Settings { dark: bool, recent: Vec<String> }
//!
//! let mut store = Store::new("my-app").expect("config folder");
//! let mut settings: Settings = store.load_or_default("settings");
//! settings.dark = true;
//! store.save("settings", &settings).expect("save");
//! ```
//!
//! Folders: `%APPDATA%\<app>` on Windows, `~/Library/Application Support/<app>`
//! on macOS, `$XDG_CONFIG_HOME/<app>` (or `~/.config/<app>`) elsewhere.
//! `IRUI_CONFIG_DIR` overrides all of them, which tests and portable
//! installs use. Enable with the `persist` feature; your types need
//! `serde::Serialize` / `Deserialize`.

use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::HashMap;
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

/// A load or save failure, with the file it concerns.
#[derive(Debug)]
pub enum PersistError {
    /// Reading or writing the file failed.
    Io(PathBuf, std::io::Error),
    /// The file is not valid JSON for the type, or the value cannot be
    /// serialised.
    Format(PathBuf, serde_json::Error),
}

impl fmt::Display for PersistError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PersistError::Io(p, e) => write!(f, "{}: {e}", p.display()),
            PersistError::Format(p, e) => write!(f, "{}: {e}", p.display()),
        }
    }
}

impl std::error::Error for PersistError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PersistError::Io(_, e) => Some(e),
            PersistError::Format(_, e) => Some(e),
        }
    }
}

/// The config folder for `app` on this platform (see the module docs), or
/// `None` when the environment names none.
pub fn config_dir(app: &str) -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(d) = env("IRUI_CONFIG_DIR") {
        return Some(d.join(app));
    }
    let base = if cfg!(windows) {
        env("APPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library").join("Application Support"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config")))
    };
    base.map(|b| b.join(app))
}

fn hash(bytes: &[u8]) -> u64 {
    irui_core::core::fnv1a(0xcbf2_9ce4_8422_2325, bytes)
}

/// A folder of JSON documents, one per key.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    saved: HashMap<String, u64>,
}

impl Store {
    /// The store for `app` in the platform config folder. Fails only when
    /// no folder can be named (no `HOME`/`APPDATA`); the folder itself is
    /// created on the first save.
    pub fn new(app: &str) -> std::io::Result<Self> {
        check_key(app);
        config_dir(app).map(Self::at).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no config folder: set HOME, APPDATA or IRUI_CONFIG_DIR",
            )
        })
    }

    /// A store in `dir`.
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            saved: HashMap::new(),
        }
    }

    /// The folder this store uses.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file that holds `key`.
    pub fn path(&self, key: &str) -> PathBuf {
        check_key(key);
        self.dir.join(format!("{key}.json"))
    }

    /// Load `key`. `Ok(None)` when it was never saved.
    pub fn load<T: DeserializeOwned>(&mut self, key: &str) -> Result<Option<T>, PersistError> {
        let path = self.path(key);
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(PersistError::Io(path, e)),
        };
        let v = serde_json::from_slice(&bytes).map_err(|e| PersistError::Format(path, e))?;
        self.saved.insert(key.to_owned(), hash(&bytes));
        Ok(Some(v))
    }

    /// Load `key`, or `T::default()` when it was never saved or cannot be
    /// read. An unreadable file (say, from an older app version) is moved to
    /// `<key>.json.bad` rather than lost, and the default is used.
    pub fn load_or_default<T: DeserializeOwned + Default>(&mut self, key: &str) -> T {
        match self.load(key) {
            Ok(v) => v.unwrap_or_default(),
            Err(PersistError::Format(p, _)) => {
                let _ = std::fs::rename(&p, p.with_extension("json.bad"));
                T::default()
            }
            Err(PersistError::Io(..)) => T::default(),
        }
    }

    /// Save `value` under `key`. Returns `Ok(false)` without touching the
    /// disk when the JSON equals what was last loaded or saved for `key`.
    pub fn save<T: Serialize + ?Sized>(
        &mut self,
        key: &str,
        value: &T,
    ) -> Result<bool, PersistError> {
        let path = self.path(key);
        let mut bytes =
            serde_json::to_vec_pretty(value).map_err(|e| PersistError::Format(path.clone(), e))?;
        bytes.push(b'\n');
        let h = hash(&bytes);
        if self.saved.get(key) == Some(&h) {
            return Ok(false);
        }
        write_atomic(&path, &bytes).map_err(|e| PersistError::Io(path, e))?;
        self.saved.insert(key.to_owned(), h);
        Ok(true)
    }

    /// Delete `key`'s file. Returns whether it existed.
    pub fn remove(&mut self, key: &str) -> Result<bool, PersistError> {
        let path = self.path(key);
        self.saved.remove(key);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(PersistError::Io(path, e)),
        }
    }
}

fn check_key(key: &str) {
    assert!(
        !key.is_empty()
            && !key.starts_with('.')
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')),
        "persist key {key:?}: use ASCII letters, digits, '_', '-' and '.'"
    );
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension(format!("json.tmp{}", std::process::id()));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        // Replaces the old file in one step on every platform std supports.
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    struct Settings {
        dark: bool,
        zoom: f32,
        recent: Vec<String>,
    }

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("irui-persist-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn roundtrip_and_skip_unchanged() {
        let dir = temp("rt");
        let mut s = Store::at(&dir);
        assert_eq!(s.load::<Settings>("settings").unwrap(), None);
        let mut v = Settings {
            dark: true,
            zoom: 1.25,
            recent: vec!["a.txt".into()],
        };
        assert!(s.save("settings", &v).unwrap());
        assert!(!s.save("settings", &v).unwrap(), "unchanged: no write");
        v.zoom = 2.0;
        assert!(s.save("settings", &v).unwrap());
        // A fresh store reads it back and knows it is current.
        let mut s2 = Store::at(&dir);
        assert_eq!(s2.load::<Settings>("settings").unwrap(), Some(v));
        let same: Settings = Store::at(&dir).load_or_default("settings");
        assert!(!s2.save("settings", &same).unwrap());
        assert!(std::fs::read_dir(&dir)
            .unwrap()
            .all(|e| { !e.unwrap().file_name().to_string_lossy().contains(".tmp") }));
        assert!(s2.remove("settings").unwrap() && !s2.remove("settings").unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_file_is_kept_aside() {
        let dir = temp("bad");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), "{ not json").unwrap();
        let mut s = Store::at(&dir);
        assert!(matches!(
            s.load::<Settings>("settings"),
            Err(PersistError::Format(..))
        ));
        let v: Settings = s.load_or_default("settings");
        assert_eq!(v, Settings::default());
        assert!(dir.join("settings.json.bad").exists() && !dir.join("settings.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[should_panic(expected = "persist key")]
    fn keys_cannot_escape_the_folder() {
        Store::at("x").path("../etc/passwd");
    }

    #[test]
    fn config_dir_names_the_app() {
        // Whatever the platform, the app name is the last component.
        if let Some(d) = config_dir("irui-test") {
            assert_eq!(d.file_name().unwrap(), "irui-test");
        }
    }
}
