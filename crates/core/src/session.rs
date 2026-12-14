//! Crash recovery: a small file that says whether the last run ended cleanly.

use serde::{Deserialize, Serialize};

use crate::DEFAULT_PROFILE;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Session {
    /// Set while the app runs, cleared on a clean exit.
    pub running: bool,
    /// Profile applied last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
}

impl Session {
    /// The previous run crashed (or was killed) while a profile other than the
    /// default was applied: the default should be restored at startup.
    pub fn needs_recovery(&self) -> bool {
        self.running && self.active.as_deref().is_some_and(|p| p != DEFAULT_PROFILE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(running: bool, active: Option<&str>) -> Session {
        Session {
            running,
            active: active.map(str::to_owned),
        }
    }

    #[test]
    fn recovery_only_after_unclean_exit_with_a_profile_applied() {
        assert!(s(true, Some("tarkov")).needs_recovery());
        assert!(!s(false, Some("tarkov")).needs_recovery(), "clean exit");
        assert!(
            !s(true, Some(DEFAULT_PROFILE)).needs_recovery(),
            "already at default"
        );
        assert!(!s(true, None).needs_recovery(), "nothing applied");
    }
}
