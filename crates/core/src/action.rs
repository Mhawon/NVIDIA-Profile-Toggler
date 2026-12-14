//! What a hotkey does, and how it picks the profile to apply.

use serde::{Deserialize, Serialize};

/// Reserved profile ID for the user-validated display state ("Default").
pub const DEFAULT_PROFILE: &str = "default";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// Apply one profile.
    Switch(String),
    /// Alternate between two profiles.
    Toggle([String; 2]),
    /// Go through several profiles in order, wrapping around.
    Cycle(Vec<String>),
    /// Restore "Default" on every display.
    Reset,
}

impl Action {
    /// Profile IDs this action refers to.
    pub fn profiles(&self) -> Vec<&str> {
        match self {
            Self::Switch(p) => vec![p.as_str()],
            Self::Toggle(pair) => pair.iter().map(String::as_str).collect(),
            Self::Cycle(list) => list.iter().map(String::as_str).collect(),
            Self::Reset => vec![DEFAULT_PROFILE],
        }
    }

    /// The profile to apply next, given the one currently active.
    ///
    /// Decisions are based on the real active profile rather than on per-hotkey
    /// memory, so several hotkeys sharing profiles never get out of sync.
    pub fn next_profile<'a>(&'a self, active: Option<&str>) -> Option<&'a str> {
        match self {
            Self::Switch(p) => Some(p),
            Self::Reset => Some(DEFAULT_PROFILE),
            // Like the legacy app: from anything but B, go to B; from B, back to A.
            Self::Toggle([a, b]) => Some(if active == Some(b.as_str()) { a } else { b }),
            Self::Cycle(list) => {
                let next = match active.and_then(|id| list.iter().position(|p| p == id)) {
                    Some(i) => (i + 1) % list.len(),
                    None => 0,
                };
                list.get(next).map(String::as_str)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> String {
        v.to_owned()
    }

    #[test]
    fn toggle_alternates_from_real_state() {
        let t = Action::Toggle([s("default"), s("tarkov")]);
        assert_eq!(t.next_profile(Some("default")), Some("tarkov"));
        assert_eq!(t.next_profile(Some("tarkov")), Some("default"));
        assert_eq!(t.next_profile(None), Some("tarkov"));
        // Another hotkey applied "bright": toggling goes to B, like from default.
        assert_eq!(t.next_profile(Some("bright")), Some("tarkov"));
    }

    #[test]
    fn cycle_wraps_and_restarts_when_outside() {
        let c = Action::Cycle(vec![s("a"), s("b"), s("c")]);
        assert_eq!(c.next_profile(Some("a")), Some("b"));
        assert_eq!(c.next_profile(Some("c")), Some("a"));
        assert_eq!(c.next_profile(Some("zzz")), Some("a"));
        assert_eq!(Action::Cycle(vec![]).next_profile(None), None);
    }

    #[test]
    fn reset_targets_default() {
        assert_eq!(
            Action::Reset.next_profile(Some("tarkov")),
            Some(DEFAULT_PROFILE)
        );
    }
}
