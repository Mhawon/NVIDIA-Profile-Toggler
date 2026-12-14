//! Hotkey combinations such as `Ctrl+Alt+F3`.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A key plus modifiers. Stored in config files as text, e.g. `"Ctrl+Shift+F3"`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Canonical key name from [`KEYS`], e.g. "F3", "A", "Numpad1".
    pub key: &'static str,
}

/// (display name, W3C `KeyboardEvent.code`) for every supported key.
pub const KEYS: &[(&str, &str)] = &[
    ("A", "KeyA"),
    ("B", "KeyB"),
    ("C", "KeyC"),
    ("D", "KeyD"),
    ("E", "KeyE"),
    ("F", "KeyF"),
    ("G", "KeyG"),
    ("H", "KeyH"),
    ("I", "KeyI"),
    ("J", "KeyJ"),
    ("K", "KeyK"),
    ("L", "KeyL"),
    ("M", "KeyM"),
    ("N", "KeyN"),
    ("O", "KeyO"),
    ("P", "KeyP"),
    ("Q", "KeyQ"),
    ("R", "KeyR"),
    ("S", "KeyS"),
    ("T", "KeyT"),
    ("U", "KeyU"),
    ("V", "KeyV"),
    ("W", "KeyW"),
    ("X", "KeyX"),
    ("Y", "KeyY"),
    ("Z", "KeyZ"),
    ("0", "Digit0"),
    ("1", "Digit1"),
    ("2", "Digit2"),
    ("3", "Digit3"),
    ("4", "Digit4"),
    ("5", "Digit5"),
    ("6", "Digit6"),
    ("7", "Digit7"),
    ("8", "Digit8"),
    ("9", "Digit9"),
    ("F1", "F1"),
    ("F2", "F2"),
    ("F3", "F3"),
    ("F4", "F4"),
    ("F5", "F5"),
    ("F6", "F6"),
    ("F7", "F7"),
    ("F8", "F8"),
    ("F9", "F9"),
    ("F10", "F10"),
    ("F11", "F11"),
    ("F12", "F12"),
    ("F13", "F13"),
    ("F14", "F14"),
    ("F15", "F15"),
    ("F16", "F16"),
    ("F17", "F17"),
    ("F18", "F18"),
    ("F19", "F19"),
    ("F20", "F20"),
    ("F21", "F21"),
    ("F22", "F22"),
    ("F23", "F23"),
    ("F24", "F24"),
    ("Numpad0", "Numpad0"),
    ("Numpad1", "Numpad1"),
    ("Numpad2", "Numpad2"),
    ("Numpad3", "Numpad3"),
    ("Numpad4", "Numpad4"),
    ("Numpad5", "Numpad5"),
    ("Numpad6", "Numpad6"),
    ("Numpad7", "Numpad7"),
    ("Numpad8", "Numpad8"),
    ("Numpad9", "Numpad9"),
    ("NumpadAdd", "NumpadAdd"),
    ("NumpadSubtract", "NumpadSubtract"),
    ("NumpadMultiply", "NumpadMultiply"),
    ("NumpadDivide", "NumpadDivide"),
    ("NumpadDecimal", "NumpadDecimal"),
    ("NumpadEnter", "NumpadEnter"),
    ("Space", "Space"),
    ("Tab", "Tab"),
    ("Enter", "Enter"),
    ("Backspace", "Backspace"),
    ("Escape", "Escape"),
    ("Insert", "Insert"),
    ("Delete", "Delete"),
    ("Home", "Home"),
    ("End", "End"),
    ("PageUp", "PageUp"),
    ("PageDown", "PageDown"),
    ("Up", "ArrowUp"),
    ("Down", "ArrowDown"),
    ("Left", "ArrowLeft"),
    ("Right", "ArrowRight"),
    ("PrintScreen", "PrintScreen"),
    ("ScrollLock", "ScrollLock"),
    ("Pause", "Pause"),
    ("Minus", "Minus"),
    ("Equal", "Equal"),
    ("BracketLeft", "BracketLeft"),
    ("BracketRight", "BracketRight"),
    ("Backslash", "Backslash"),
    ("Semicolon", "Semicolon"),
    ("Quote", "Quote"),
    ("Backquote", "Backquote"),
    ("Comma", "Comma"),
    ("Period", "Period"),
    ("Slash", "Slash"),
];

/// Keys that may be used without a modifier: they do not type text.
fn usable_alone(key: &str) -> bool {
    (key.starts_with('F') && key[1..].parse::<u8>().is_ok())
        || key.starts_with("Numpad")
        || matches!(key, "Pause" | "ScrollLock" | "PrintScreen")
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HotkeyError {
    #[error("empty hotkey")]
    Empty,
    #[error("unknown key or modifier \"{0}\"")]
    UnknownKey(String),
    #[error("\"{0}\" has no key, only modifiers")]
    NoKey(String),
    #[error("\"{0}\" has more than one key")]
    SeveralKeys(String),
    #[error("\"{0}\" needs Ctrl, Alt, Shift or Win: it would block normal typing")]
    NeedsModifier(String),
}

impl Hotkey {
    /// Builds a hotkey from a captured key press: W3C `code` (as reported by the
    /// keyboard, independent of the layout) plus modifiers. Same rules as parsing.
    pub fn from_code(
        code: &str,
        ctrl: bool,
        alt: bool,
        shift: bool,
        win: bool,
    ) -> Result<Self, HotkeyError> {
        let key = KEYS
            .iter()
            .find(|(_, c)| *c == code)
            .map(|(name, _)| *name)
            .ok_or_else(|| HotkeyError::UnknownKey(code.to_owned()))?;
        let hotkey = Self {
            ctrl,
            alt,
            shift,
            win,
            key,
        };
        if !(ctrl || alt || shift || win) && !usable_alone(key) {
            return Err(HotkeyError::NeedsModifier(hotkey.to_string()));
        }
        Ok(hotkey)
    }

    /// W3C key code, as used by keyboard-hook libraries.
    pub fn code(&self) -> &'static str {
        KEYS.iter()
            .find(|(name, _)| *name == self.key)
            .map_or(self.key, |(_, code)| code)
    }
}

impl FromStr for Hotkey {
    type Err = HotkeyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.trim().is_empty() {
            return Err(HotkeyError::Empty);
        }
        let mut hotkey = Hotkey {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            key: "",
        };
        for part in s.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => hotkey.ctrl = true,
                "alt" => hotkey.alt = true,
                "shift" => hotkey.shift = true,
                "win" | "super" | "meta" => hotkey.win = true,
                _ => {
                    let key = KEYS
                        .iter()
                        .find(|(name, code)| {
                            name.eq_ignore_ascii_case(part) || code.eq_ignore_ascii_case(part)
                        })
                        .map(|(name, _)| *name)
                        .ok_or_else(|| HotkeyError::UnknownKey(part.to_owned()))?;
                    if !hotkey.key.is_empty() {
                        return Err(HotkeyError::SeveralKeys(s.to_owned()));
                    }
                    hotkey.key = key;
                }
            }
        }
        if hotkey.key.is_empty() {
            return Err(HotkeyError::NoKey(s.to_owned()));
        }
        let modifiers = hotkey.ctrl || hotkey.alt || hotkey.shift || hotkey.win;
        if !modifiers && !usable_alone(hotkey.key) {
            return Err(HotkeyError::NeedsModifier(s.to_owned()));
        }
        Ok(hotkey)
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (self.win, "Win"),
        ] {
            if on {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(self.key)
    }
}

impl Serialize for Hotkey {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Hotkey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_captured_key_code() {
        let h = Hotkey::from_code("KeyQ", true, false, true, false).unwrap();
        assert_eq!(h.to_string(), "Ctrl+Shift+Q");
        assert_eq!(
            Hotkey::from_code("ArrowUp", false, true, false, false)
                .unwrap()
                .to_string(),
            "Alt+Up"
        );
        assert!(Hotkey::from_code("F9", false, false, false, false).is_ok());
        assert!(matches!(
            Hotkey::from_code("KeyQ", false, false, false, false),
            Err(HotkeyError::NeedsModifier(_))
        ));
        assert!(Hotkey::from_code("LaunchMail", true, false, false, false).is_err());
    }

    #[test]
    fn parses_and_formats_canonically() {
        let hk: Hotkey = "shift + ctrl+f3".parse().unwrap();
        assert_eq!(hk.to_string(), "Ctrl+Shift+F3");
        assert_eq!(hk.code(), "F3");
        assert_eq!("Alt+KeyA".parse::<Hotkey>().unwrap().to_string(), "Alt+A");
        assert_eq!("Win+left".parse::<Hotkey>().unwrap().code(), "ArrowLeft");
    }

    #[test]
    fn function_and_numpad_keys_work_alone() {
        assert!("F9".parse::<Hotkey>().is_ok());
        assert!("Numpad5".parse::<Hotkey>().is_ok());
    }

    #[test]
    fn rejects_invalid_combinations() {
        assert_eq!(
            "A".parse::<Hotkey>(),
            Err(HotkeyError::NeedsModifier("A".into()))
        );
        assert_eq!(
            "Ctrl+Shift".parse::<Hotkey>(),
            Err(HotkeyError::NoKey("Ctrl+Shift".into()))
        );
        assert!(matches!(
            "Ctrl+A+B".parse::<Hotkey>(),
            Err(HotkeyError::SeveralKeys(_))
        ));
        assert!(matches!(
            "Ctrl+Banana".parse::<Hotkey>(),
            Err(HotkeyError::UnknownKey(_))
        ));
        assert_eq!("".parse::<Hotkey>(), Err(HotkeyError::Empty));
    }
}
