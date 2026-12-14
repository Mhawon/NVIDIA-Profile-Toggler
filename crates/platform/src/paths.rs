//! Where the app keeps its files.
//!
//! - `config.toml` (profiles, hotkeys, settings) roams with the user: `%APPDATA%`.
//! - `default.toml` (the validated default) and `session.toml` describe this PC's
//!   monitors: `%LOCALAPPDATA%`, next to the logs.
//!
//! Portable mode: when a file named `portable` sits next to the executable, everything
//! goes to a `data` folder beside it instead.

use std::path::{Path, PathBuf};

pub const APP_DIR_NAME: &str = "NVIDIA Profile Toggler";
pub const PORTABLE_MARKER: &str = "portable";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub config: PathBuf,
    pub default: PathBuf,
    pub session: PathBuf,
    pub logs: PathBuf,
    pub portable: bool,
}

impl AppPaths {
    /// Resolves the paths for the running executable.
    pub fn resolve() -> anyhow::Result<Self> {
        let exe_dir = std::env::current_exe()?
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| anyhow::anyhow!("executable has no parent directory"))?;
        if exe_dir.join(PORTABLE_MARKER).is_file() {
            return Ok(Self::in_dirs(
                &exe_dir.join("data"),
                &exe_dir.join("data"),
                true,
            ));
        }
        let base =
            directories::BaseDirs::new().ok_or_else(|| anyhow::anyhow!("no home directory"))?;
        Ok(Self::in_dirs(
            &base.config_dir().join(APP_DIR_NAME),
            &base.data_local_dir().join(APP_DIR_NAME),
            false,
        ))
    }

    fn in_dirs(roaming: &Path, local: &Path, portable: bool) -> Self {
        Self {
            config: roaming.join("config.toml"),
            default: local.join("default.toml"),
            session: local.join("session.toml"),
            logs: local.join("logs"),
            portable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_layout_keeps_everything_together() {
        let p = AppPaths::in_dirs(Path::new("app/data"), Path::new("app/data"), true);
        assert_eq!(p.config, Path::new("app/data/config.toml"));
        assert_eq!(p.default, Path::new("app/data/default.toml"));
        assert!(p.logs.starts_with("app/data"));
    }

    #[test]
    fn resolves_somewhere() {
        let p = AppPaths::resolve().unwrap();
        assert!(p.config.ends_with("config.toml"));
    }
}
