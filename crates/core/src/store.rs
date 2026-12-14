//! Loading and saving the app's files safely.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde::de::DeserializeOwned;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("cannot access {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The file was unreadable; it was moved aside so it is never overwritten.
    #[error("{path} is invalid ({message}); it was kept as {kept_as}")]
    Invalid {
        path: PathBuf,
        message: String,
        kept_as: PathBuf,
    },
    #[error("cannot serialize: {0}")]
    Serialize(String),
}

/// Reads a TOML file. `Ok(None)` when it does not exist. An invalid file is moved
/// aside (see [`StoreError::Invalid`]) so that saving defaults never destroys it.
pub fn load<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, StoreError> {
    match read(path)? {
        None => Ok(None),
        Some(Ok(value)) => Ok(Some(value)),
        Some(Err(message)) => Err(StoreError::Invalid {
            path: path.to_owned(),
            message,
            kept_as: set_aside(path),
        }),
    }
}

/// Reads a TOML file without touching it: `Some(Err(message))` when it does not parse.
/// Used to reload a file the user is editing, where a typo must not move it away.
pub fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<Result<T, String>>, StoreError> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(toml::from_str(&text).map_err(|e| e.to_string()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(StoreError::Io {
            path: path.to_owned(),
            source,
        }),
    }
}

/// Writes a TOML file atomically: a crash mid-write never leaves a truncated file.
pub fn save<T: Serialize>(path: &Path, value: &T) -> Result<(), StoreError> {
    let text = toml::to_string_pretty(value).map_err(|e| StoreError::Serialize(e.to_string()))?;
    write_atomic(path, text.as_bytes())
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let io = |source| StoreError::Io {
        path: path.to_owned(),
        source,
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(io)?;
    }
    let tmp = path.with_extension("tmp");
    {
        let mut file = fs::File::create(&tmp).map_err(io)?;
        file.write_all(bytes).map_err(io)?;
        file.sync_all().map_err(io)?;
    }
    fs::rename(&tmp, path).map_err(io)
}

/// Renames a broken file to `<name>.broken-<unix time>` and returns the new path.
fn set_aside(path: &Path) -> PathBuf {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".broken-{secs}"));
    let target = path.with_file_name(name);
    if fs::rename(path, &target).is_ok() {
        target
    } else {
        path.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;

    #[test]
    fn save_then_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("config.toml");
        assert!(load::<Config>(&path).unwrap().is_none());
        save(&path, &Config::default()).unwrap();
        assert_eq!(load::<Config>(&path).unwrap(), Some(Config::default()));
        assert!(!path.with_extension("tmp").exists());
    }

    #[test]
    fn broken_file_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "this is = = not toml").unwrap();
        match load::<Config>(&path) {
            Err(StoreError::Invalid { kept_as, .. }) => {
                assert!(kept_as.exists());
                assert!(!path.exists());
            }
            other => panic!("expected Invalid, got {other:?}"),
        }
    }
}
