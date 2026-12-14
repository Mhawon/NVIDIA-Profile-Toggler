//! The user configuration file (`config.toml`).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::action::{Action, DEFAULT_PROFILE};
use crate::hotkey::Hotkey;
use crate::profile::Profile;

pub const CONFIG_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub version: u32,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub hotkeys: Vec<HotkeyBinding>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            settings: Settings::default(),
            profiles: Vec::new(),
            hotkeys: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub start_with_windows: bool,
    pub start_hidden: bool,
    pub hide_on_close: bool,
    /// Restore "Default" on every display when the app quits.
    pub restore_default_on_exit: bool,
    pub guard: Guard,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            start_with_windows: false,
            start_hidden: false,
            hide_on_close: true,
            restore_default_on_exit: true,
            guard: Guard::default(),
        }
    }
}

/// Re-applies the active profile when something else changes the display state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Guard {
    /// React to display changes, resume from sleep and session unlock.
    pub enabled: bool,
    /// Also check periodically (milliseconds); 0 disables polling.
    pub poll_ms: u32,
}

impl Default for Guard {
    fn default() -> Self {
        Self {
            enabled: true,
            poll_ms: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HotkeyBinding {
    pub keys: Hotkey,
    pub action: Action,
}

impl Config {
    pub fn profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// Every problem found, in a form that can be shown to the user. Empty when valid.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.version > CONFIG_VERSION {
            problems.push(format!(
                "config version {} is newer than this app supports ({CONFIG_VERSION}); please update the app",
                self.version
            ));
        }

        let mut ids = HashSet::new();
        for p in &self.profiles {
            if p.id.trim().is_empty() {
                problems.push(format!("profile \"{}\" has an empty id", p.name));
            } else if p.id == DEFAULT_PROFILE {
                problems.push(format!(
                    "profile id \"{DEFAULT_PROFILE}\" is reserved for the validated default"
                ));
            } else if !ids.insert(p.id.as_str()) {
                problems.push(format!("profile id \"{}\" is used more than once", p.id));
            }
            if let Err(e) = p.color.validate() {
                problems.push(format!("profile \"{}\": {e}", p.name));
            }
        }

        let mut keys = HashSet::new();
        for binding in &self.hotkeys {
            if !keys.insert(&binding.keys) {
                problems.push(format!(
                    "hotkey {} is assigned more than once",
                    binding.keys
                ));
            }
            for id in binding.action.profiles() {
                if id != DEFAULT_PROFILE && self.profile(id).is_none() {
                    problems.push(format!(
                        "hotkey {} refers to unknown profile \"{id}\"",
                        binding.keys
                    ));
                }
            }
            match &binding.action {
                Action::Toggle([a, b]) if a == b => {
                    problems.push(format!(
                        "hotkey {} toggles \"{a}\" with itself",
                        binding.keys
                    ));
                }
                Action::Cycle(list) if list.len() < 2 => {
                    problems.push(format!(
                        "hotkey {} must cycle through at least two profiles",
                        binding.keys
                    ));
                }
                _ => {}
            }
        }
        problems
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
version = 1

[settings]
start_hidden = true

[[profiles]]
id = "tarkov"
name = "Tarkov"
vibrance = 90
brightness = 0.55
contrast = 0.7
gamma = 2.8

[[profiles]]
id = "desk"
name = "Desktop, left screen"
vibrance = 60
brightness = 0.5
contrast = 0.5
gamma = 1.0
displays = ["ACR0604-0461D9BA"]

[[hotkeys]]
keys = "Ctrl+F3"
action = { toggle = ["default", "tarkov"] }

[[hotkeys]]
keys = "Ctrl+Alt+F12"
action = "reset"
"#;

    #[test]
    fn parses_sample_and_round_trips() {
        let config: Config = toml::from_str(SAMPLE).unwrap();
        assert!(config.problems().is_empty(), "{:?}", config.problems());
        assert!(config.settings.start_hidden);
        assert!(
            config.settings.restore_default_on_exit,
            "defaults fill missing settings"
        );
        assert_eq!(
            config.profile("desk").unwrap().displays,
            crate::Displays::Only(vec!["ACR0604-0461D9BA".into()])
        );
        assert_eq!(config.hotkeys[1].action, Action::Reset);

        let again: Config = toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
        assert_eq!(again, config);
    }

    #[test]
    fn reports_problems() {
        let mut config: Config = toml::from_str(SAMPLE).unwrap();
        config.profiles[1].id = "tarkov".into();
        config.hotkeys.push(config.hotkeys[0].clone());
        config.hotkeys.push(HotkeyBinding {
            keys: "F9".parse().unwrap(),
            action: Action::Switch("nope".into()),
        });
        let problems = config.problems().join("\n");
        assert!(problems.contains("used more than once"), "{problems}");
        assert!(problems.contains("assigned more than once"), "{problems}");
        assert!(problems.contains("unknown profile \"nope\""), "{problems}");
    }

    #[test]
    fn bad_hotkey_text_is_a_parse_error() {
        let text = SAMPLE.replace("Ctrl+F3", "Q");
        let err = toml::from_str::<Config>(&text).unwrap_err().to_string();
        assert!(err.contains("needs Ctrl, Alt, Shift or Win"), "{err}");
    }
}
