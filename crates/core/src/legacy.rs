//! Import of the legacy C# app's `config.json`.

use std::collections::HashSet;

use serde::Deserialize;

use crate::action::{Action, DEFAULT_PROFILE};
use crate::config::{Config, HotkeyBinding};
use crate::hotkey::Hotkey;
use crate::profile::{ColorSettings, Displays, Profile};

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct LegacyConfig {
    #[serde(default)]
    profiles: Vec<LegacyProfile>,
    #[serde(default)]
    hotkeys: Vec<LegacyHotkey>,
    #[serde(default)]
    start_minimized: bool,
    #[serde(default)]
    start_with_windows: bool,
    #[serde(default)]
    hide_on_close: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct LegacyProfile {
    id: String,
    name: String,
    vibrance: i32,
    brightness: f32,
    contrast: f32,
    gamma: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct LegacyHotkey {
    key: i32,
    modifiers: u32,
    logic_type: i32,
    #[serde(default)]
    profile_ids: Vec<String>,
}

pub struct Imported {
    pub config: Config,
    /// What could not be imported as-is, for the user.
    pub warnings: Vec<String>,
}

pub fn import(json: &str) -> Result<Imported, String> {
    let legacy: LegacyConfig =
        serde_json::from_str(json).map_err(|e| format!("not a legacy config.json: {e}"))?;
    let mut warnings = Vec::new();
    let mut config = Config::default();
    config.settings.start_hidden = legacy.start_minimized;
    config.settings.start_with_windows = legacy.start_with_windows;
    config.settings.hide_on_close = legacy.hide_on_close;

    // Legacy GUID -> new profile id.
    let mut id_map = Vec::new();
    let mut used: HashSet<String> = HashSet::from([DEFAULT_PROFILE.to_owned()]);
    for p in legacy.profiles {
        let id = unique_id(&p.name, &mut used);
        let color = ColorSettings {
            vibrance: clamp_warn(
                p.vibrance as f32,
                ColorSettings::VIBRANCE_RANGE.0.into(),
                ColorSettings::VIBRANCE_RANGE.1.into(),
                &p.name,
                "vibrance",
                &mut warnings,
            ) as u8,
            brightness: clamp_warn(p.brightness, 0.0, 1.0, &p.name, "brightness", &mut warnings),
            contrast: clamp_warn(p.contrast, 0.0, 1.0, &p.name, "contrast", &mut warnings),
            gamma: clamp_warn(
                p.gamma,
                ColorSettings::GAMMA_RANGE.0,
                ColorSettings::GAMMA_RANGE.1,
                &p.name,
                "gamma",
                &mut warnings,
            ),
        };
        id_map.push((p.id.to_ascii_lowercase(), id.clone()));
        // "Default" now names the validated default: keep the two apart.
        let name = if id == "legacy-default" {
            format!("{} (previous app)", p.name)
        } else {
            p.name
        };
        config.profiles.push(Profile {
            id,
            name,
            color,
            displays: Displays::All,
        });
    }
    let lookup = |guid: &str| {
        id_map
            .iter()
            .find(|(g, _)| g.eq_ignore_ascii_case(guid))
            .map(|(_, id)| id.clone())
    };

    for h in legacy.hotkeys {
        let Some(keys) = legacy_hotkey(h.key, h.modifiers) else {
            warnings.push(format!(
                "a hotkey uses an unsupported legacy key code ({}): skipped",
                h.key
            ));
            continue;
        };
        let keys: Hotkey = match keys.parse() {
            Ok(k) => k,
            Err(e) => {
                warnings.push(format!("hotkey {keys}: {e}; skipped"));
                continue;
            }
        };
        let ids: Option<Vec<String>> = h.profile_ids.iter().map(|g| lookup(g)).collect();
        let action = match (h.logic_type, ids.as_deref()) {
            (0, Some([p, ..])) => Action::Switch(p.clone()),
            (1, Some([a, b, ..])) => Action::Toggle([a.clone(), b.clone()]),
            _ => {
                warnings.push(format!(
                    "hotkey {keys} refers to a missing profile: skipped"
                ));
                continue;
            }
        };
        config.hotkeys.push(HotkeyBinding { keys, action });
    }

    warnings.push(
        "display selection was not imported (the legacy app identified screens in a way that changes \
         across reconnects): imported profiles apply to all displays"
            .into(),
    );
    Ok(Imported { config, warnings })
}

/// Avalonia `Key` value + `KeyModifiers` flags -> hotkey text. The legacy app only
/// supported letters, digits, F1-F12 and Space.
fn legacy_hotkey(key: i32, modifiers: u32) -> Option<String> {
    let key = match key {
        18 => "Space".to_owned(),
        34..=43 => char::from(b'0' + (key - 34) as u8).to_string(),
        44..=69 => char::from(b'A' + (key - 44) as u8).to_string(),
        90..=113 => format!("F{}", key - 89),
        _ => return None,
    };
    let mut text = String::new();
    for (flag, name) in [(2, "Ctrl+"), (1, "Alt+"), (4, "Shift+"), (8, "Win+")] {
        if modifiers & flag != 0 {
            text.push_str(name);
        }
    }
    text.push_str(&key);
    Some(text)
}

fn unique_id(name: &str, used: &mut HashSet<String>) -> String {
    let slug: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let base = match slug.as_str() {
        "" => "profile".to_owned(),
        DEFAULT_PROFILE => "legacy-default".to_owned(),
        _ => slug,
    };
    let mut id = base.clone();
    let mut n = 2;
    while !used.insert(id.clone()) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

fn clamp_warn(
    value: f32,
    min: f32,
    max: f32,
    profile: &str,
    field: &str,
    warnings: &mut Vec<String>,
) -> f32 {
    let clamped = if value.is_finite() {
        value.clamp(min, max)
    } else {
        (min + max) / 2.0
    };
    if clamped != value {
        warnings.push(format!(
            "profile \"{profile}\": {field} {value} adjusted to {clamped}"
        ));
    }
    clamped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_real_legacy_config() {
        let imported = import(include_str!("../tests/data/legacy_config.json")).unwrap();
        let c = &imported.config;
        assert!(c.problems().is_empty(), "{:?}", c.problems());

        let ids: Vec<_> = c.profiles.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["legacy-default", "tarkov"]);
        let tarkov = c.profile("tarkov").unwrap();
        assert_eq!(
            tarkov.color,
            ColorSettings {
                vibrance: 90,
                brightness: 0.55,
                contrast: 0.7,
                gamma: 2.8
            }
        );

        assert_eq!(c.hotkeys.len(), 2);
        assert_eq!(c.hotkeys[0].keys.to_string(), "Ctrl+F3");
        assert_eq!(
            c.hotkeys[0].action,
            Action::Toggle(["legacy-default".into(), "tarkov".into()])
        );
        assert_eq!(c.hotkeys[1].keys.to_string(), "Ctrl+F6");
        assert_eq!(c.hotkeys[1].action, Action::Switch("legacy-default".into()));

        assert!(
            c.settings.start_hidden && c.settings.hide_on_close && !c.settings.start_with_windows
        );
        assert_eq!(imported.warnings.len(), 1, "{:?}", imported.warnings);
    }

    #[test]
    fn skips_what_it_cannot_map() {
        let json = r#"{"Profiles":[{"Id":"a","Name":"Very Bright!","Vibrance":150,"Brightness":0.5,"Contrast":0.5,"Gamma":1}],
                      "Hotkeys":[{"Key":200,"Modifiers":2,"LogicType":0,"ProfileIds":["a"]},
                                 {"Key":44,"Modifiers":0,"LogicType":0,"ProfileIds":["a"]},
                                 {"Key":92,"Modifiers":1,"LogicType":0,"ProfileIds":["missing"]}]}"#;
        let imported = import(json).unwrap();
        assert_eq!(imported.config.profiles[0].id, "very-bright");
        assert_eq!(imported.config.profiles[0].color.vibrance, 100);
        assert!(imported.config.hotkeys.is_empty());
        assert_eq!(imported.warnings.len(), 5, "{:#?}", imported.warnings);
    }
}
