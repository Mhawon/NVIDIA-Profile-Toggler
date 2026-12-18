//! Turns the engine's [`Status`] into what the window shows. Platform-independent, so the
//! `screens` example can render every page without Windows.

use npt_core::{Action, ColorSettings, DEFAULT_PROFILE, GammaRamp};
use npt_display::DisplayInfo;
use npt_display::apply::RAMP_TOLERANCE;
use npt_engine::DisplaySnapshot;
use npt_engine::service::{HotkeyStatus, ProfileStatus, Status};
use slint::{ComponentHandle, Image, ModelRc, SharedString, VecModel};

use crate::scene::{Gallery, Size, default_look, profile_look, representative};
use crate::{
    AppData, DisplayCard, Fact, HotkeyForm, HotkeyRow, MainWindow, ProfileCard, ProfileChoice,
    SentencePart,
};

/// A sentence with more profiles than this shows their pictures only.
const MAX_NAMED: usize = 2;
const MAX_PICTURES: usize = 6;

/// Shows `status`. `window_display` is the GDI name of the display the window is on.
pub fn show(
    window: &MainWindow,
    status: &Status,
    gallery: &mut Gallery,
    window_display: Option<&str>,
) {
    let w = window.global::<AppData>();
    let find = |id: &str| status.profiles.iter().find(|p| p.id == id);
    let active = status.active.as_deref().and_then(find);
    let baseline = status.baseline.as_ref();

    // What the display showing the window already does to our pictures.
    let here = status
        .displays
        .iter()
        .find(|d| Some(d.gdi_name.as_str()) == window_display)
        .or_else(|| status.displays.iter().find(|d| d.primary));
    let screen = match (active, here) {
        (Some(p), Some(d)) if p.displays.includes(&d.id.0) => profile_look(Some(d), &p.color),
        _ => default_look(here, baseline),
    };
    let look_of = |p: Option<&ProfileStatus>| match p {
        Some(p) => profile_look(representative(&status.displays, &p.displays), &p.color),
        None => default_look(here, baseline),
    };

    w.set_message(status.message.clone().unwrap_or_default().into());
    w.set_fatal(status.fatal.clone().unwrap_or_default().into());
    w.set_problems(status.problems.join("\n").into());
    w.set_has_default(status.has_default);
    w.set_setup_open(status.setup.is_some());
    if let Some(setup) = &status.setup {
        // Unchanged: the display shows it in its current colors, which is the question.
        w.set_setup_picture(gallery.picture(Size::Full, &screen, &screen));
        w.set_setup_displays(model(
            setup.iter().map(|s| snapshot_line(s).into()).collect(),
        ));
    }

    // Profiles.
    let mut cards = vec![ProfileCard {
        id: DEFAULT_PROFILE.into(),
        name: "Default".into(),
        keys: keys_for(DEFAULT_PROFILE, &status.hotkeys).into(),
        picture: gallery.picture(Size::Thumb, &look_of(None), &screen),
        active: status.active.as_deref() == Some(DEFAULT_PROFILE),
    }];
    for p in &status.profiles {
        cards.push(ProfileCard {
            id: p.id.clone().into(),
            name: p.name.clone().into(),
            keys: keys_for(&p.id, &status.hotkeys).into(),
            picture: gallery.picture(Size::Thumb, &look_of(Some(p)), &screen),
            active: status.active.as_deref() == Some(p.id.as_str()),
        });
    }
    let picture_of = |id: &str| {
        cards
            .iter()
            .find(|c| c.id.as_str() == id)
            .map(|c| (c.name.clone(), c.picture.clone()))
    };

    w.set_active_id(status.active.clone().unwrap_or_default().into());
    w.set_active_name(match (&status.active, active) {
        (None, _) => "No profile applied".into(),
        (Some(_), Some(p)) => p.name.clone().into(),
        (Some(_), None) => status.active_name.clone().into(),
    });
    w.set_active_note(if status.active.is_none() {
        "Choose one below.".into()
    } else {
        "Your displays as you validated them.".into()
    });
    w.set_active_facts(model(active.map(|p| facts(&p.color)).unwrap_or_default()));
    w.set_active_picture(gallery.picture(Size::Full, &look_of(active), &screen));
    w.set_default_picture(gallery.picture(Size::Full, &look_of(None), &screen));

    // Hotkeys.
    w.set_hotkeys(model(
        status
            .hotkeys
            .iter()
            .map(|h| HotkeyRow {
                keys: keycaps(&h.keys),
                sentence: model(sentence(&h.binding.action, &picture_of)),
                problem: h
                    .error
                    .as_deref()
                    .map(capitalize)
                    .unwrap_or_default()
                    .into(),
                spoken: format!("{}: {}", h.keys, h.action).into(),
            })
            .collect(),
    ));

    // Displays and settings.
    w.set_displays(model(
        status
            .displays
            .iter()
            .map(|d| {
                let shown = active.filter(|p| p.displays.includes(&d.id.0));
                let look = match shown {
                    Some(p) => profile_look(Some(d), &p.color),
                    None => default_look(Some(d), baseline),
                };
                DisplayCard {
                    name: d.name.clone().into(),
                    details: display_details(d, shown.map_or("Default", |p| &p.name)).into(),
                    picture: gallery.picture(Size::Thumb, &look, &screen),
                }
            })
            .collect(),
    ));
    w.set_default_note(default_note(baseline.map(|b| b.validated_at)).into());
    let s = &status.settings;
    w.set_start_with_windows(s.start_with_windows);
    w.set_start_hidden(s.start_hidden);
    w.set_hide_on_close(s.hide_on_close);
    w.set_restore_on_exit(s.restore_default_on_exit);
    w.set_guard_enabled(s.guard.enabled);

    let active_index = cards.iter().position(|c| c.active);
    w.set_profiles(model(cards));
    w.set_active_index(active_index.map_or(-1, |i| i as i32));
    gallery.tidy();
}

/// The quickest hotkey that leads to a profile, e.g. "Ctrl+F3", or nothing.
pub fn keys_for(profile: &str, hotkeys: &[HotkeyStatus]) -> String {
    let rank = |action: &Action| match action {
        Action::Switch(p) if p == profile => Some(0),
        Action::Reset if profile == DEFAULT_PROFILE => Some(1),
        Action::Toggle([_, b]) if b == profile => Some(2),
        _ => None,
    };
    hotkeys
        .iter()
        .filter(|h| h.error.is_none())
        .filter_map(|h| Some((rank(&h.binding.action)?, &h.keys)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, keys)| keys.clone())
        .unwrap_or_default()
}

/// "Ctrl+F3" as separate keys. A numpad "+" stays a key.
pub fn keycaps(keys: &str) -> ModelRc<SharedString> {
    model(
        keys.split('+')
            .filter(|k| !k.is_empty())
            .map(Into::into)
            .collect(),
    )
}

fn facts(color: &ColorSettings) -> Vec<Fact> {
    [
        ("Vibrance", color.vibrance.to_string()),
        ("Brightness", format!("{:.0}%", color.brightness * 100.0)),
        ("Contrast", format!("{:.0}%", color.contrast * 100.0)),
        ("Gamma", format!("{:.2}", color.gamma)),
    ]
    .into_iter()
    .map(|(label, value)| Fact {
        label: label.into(),
        value: value.into(),
    })
    .collect()
}

fn sentence(
    action: &Action,
    picture_of: &dyn Fn(&str) -> Option<(SharedString, Image)>,
) -> Vec<SentencePart> {
    let word = |text: &str| SentencePart {
        text: text.into(),
        ..Default::default()
    };
    let profile = |id: &str| match picture_of(id) {
        Some((name, picture)) => SentencePart {
            text: name,
            picture,
            is_profile: true,
        },
        None => word(&format!("\"{id}\" (missing)")),
    };
    match action {
        Action::Switch(p) => vec![word("Switch to"), profile(p)],
        Action::Toggle([a, b]) => vec![word("Toggle"), profile(a), word("and"), profile(b)],
        Action::Reset => vec![word("Reset every display to"), profile(DEFAULT_PROFILE)],
        Action::Cycle(list) if list.len() <= MAX_NAMED => std::iter::once(word("Cycle"))
            .chain(list.iter().map(|p| profile(p)))
            .collect(),
        Action::Cycle(list) => std::iter::once(word("Cycle"))
            .chain(
                list.iter()
                    .take(MAX_PICTURES)
                    .map(|p| profile(p))
                    .map(|mut part| {
                        if part.is_profile {
                            part.text = "".into();
                        }
                        part
                    }),
            )
            .chain([word(&format!("{} profiles", list.len()))])
            .collect(),
    }
}

/// e.g. "Tarkov. Not driven by an NVIDIA GPU: no digital vibrance."
fn display_details(display: &DisplayInfo, profile: &str) -> String {
    let notes: Vec<String> = if display.notes.is_empty() {
        vec!["All settings available".into()]
    } else {
        display.notes.iter().map(|n| capitalize(n)).collect()
    };
    format!("{profile}. {}.", notes.join(". "))
}

/// e.g. "Odyssey G7: vibrance 50, unmodified curve"
fn snapshot_line(s: &DisplaySnapshot) -> String {
    let mut parts = Vec::new();
    if let Some(level) = s.vibrance {
        parts.push(format!("vibrance {level}"));
    }
    parts.push(
        match &s.ramp {
            Some(ramp) if ramp.distance_from_identity() <= RAMP_TOLERANCE => "unmodified curve",
            Some(_) => "custom curve from another tool, kept as it is",
            None => "curve not available",
        }
        .into(),
    );
    format!("{}: {}", s.info.name, parts.join(", "))
}

fn default_note(validated_at: Option<u64>) -> String {
    let what = "Restored when you quit, when you reset, and after a crash.";
    match validated_at {
        None => "Not set up yet.".into(),
        Some(0) => what.into(),
        Some(at) => format!("Validated on {}. {what}", date(at)),
    }
}

/// "14 December 2026" (UTC) from seconds since the Unix epoch.
fn date(seconds: u64) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    // Howard Hinnant's civil_from_days, for dates after 1970. Years start in March.
    let days = seconds / 86_400 + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = (shifted + 2) % 12;
    let year = year_of_era + era * 400 + u64::from(month < 2);
    format!("{day} {} {year}", MONTHS[month as usize])
}

/// What a profile changes compared to neutral settings, in words.
pub fn effect(color: &ColorSettings) -> String {
    let ramp = GammaRamp::from_settings(color);
    let shadows = f32::from(ramp.red[64]) / 65535.0 - 64.0 / 255.0;
    let mut parts = Vec::new();
    if shadows > 0.02 {
        parts.push("brighter shadows");
    } else if shadows < -0.02 {
        parts.push("darker shadows");
    }
    match color.vibrance {
        0..=45 => parts.push("softer colors"),
        55.. => parts.push("stronger colors"),
        _ => {}
    }
    if parts.is_empty() {
        "Close to neutral".into()
    } else {
        capitalize(&parts.join(" and "))
    }
}

/// SVG path of the profile's curve in a 100×100 box (input → output, origin bottom-left).
pub fn curve_path(color: &ColorSettings) -> String {
    let ramp = GammaRamp::from_settings(color);
    let channel = ramp.channels()[0];
    let last = channel.len() - 1;
    let mut path = String::new();
    for i in (0..=last).step_by(5).chain([last]) {
        let x = i as f32 * 100.0 / last as f32;
        let y = 100.0 - f32::from(channel[i]) * 100.0 / 65535.0;
        path.push_str(if path.is_empty() { "M " } else { " L " });
        path.push_str(&format!("{x:.1} {y:.1}"));
    }
    path
}

// --- Hotkey editor ------------------------------------------------------------------

/// What the hotkey being edited does, in the order of the editor's choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Switch,
    Toggle,
    Cycle,
    Reset,
}

impl ActionKind {
    pub fn from_index(index: i32) -> Self {
        match index {
            0 => Self::Switch,
            1 => Self::Toggle,
            2 => Self::Cycle,
            _ => Self::Reset,
        }
    }

    pub fn index(self) -> i32 {
        self as i32
    }
}

/// The profiles picked for a hotkey, oldest first. Changing the action forgets nothing:
/// each action uses the latest picks it has room for.
#[derive(Debug, Clone)]
pub struct Picks {
    pub kind: ActionKind,
    picked: Vec<String>,
}

impl Picks {
    pub fn from_action(action: &Action) -> Self {
        let (kind, picked) = match action {
            Action::Switch(p) => (ActionKind::Switch, vec![p.clone()]),
            Action::Toggle(pair) => (ActionKind::Toggle, pair.to_vec()),
            Action::Cycle(list) => (ActionKind::Cycle, list.clone()),
            Action::Reset => (ActionKind::Reset, Vec::new()),
        };
        Self { kind, picked }
    }

    /// A new hotkey: the usual "toggle Default and my profile".
    pub fn new(first_profile: Option<&str>) -> Self {
        Self {
            kind: ActionKind::Toggle,
            picked: std::iter::once(DEFAULT_PROFILE)
                .chain(first_profile)
                .map(str::to_owned)
                .collect(),
        }
    }

    fn used(&self) -> &[String] {
        let room = match self.kind {
            ActionKind::Switch => 1,
            ActionKind::Toggle => 2,
            ActionKind::Cycle => usize::MAX,
            ActionKind::Reset => 0,
        };
        &self.picked[self.picked.len().saturating_sub(room)..]
    }

    /// Position of a profile in the action, from 1; 0 if it is not used.
    pub fn rank(&self, id: &str) -> i32 {
        self.used()
            .iter()
            .position(|p| p == id)
            .map_or(0, |i| i as i32 + 1)
    }

    pub fn pick(&mut self, id: &str) {
        let was_used = self.rank(id) > 0;
        if was_used && self.kind == ActionKind::Switch {
            return;
        }
        self.picked.retain(|p| p != id);
        if !was_used {
            self.picked.push(id.to_owned());
        }
    }

    pub fn action(&self) -> Result<Action, &'static str> {
        match (self.kind, self.used()) {
            (ActionKind::Switch, [p]) => Ok(Action::Switch(p.clone())),
            (ActionKind::Switch, _) => Err("Pick a profile."),
            (ActionKind::Toggle, [a, b]) => Ok(Action::Toggle([a.clone(), b.clone()])),
            (ActionKind::Toggle, _) => Err("Pick two profiles."),
            (ActionKind::Cycle, list) if list.len() >= 2 => Ok(Action::Cycle(list.to_vec())),
            (ActionKind::Cycle, _) => Err("Pick at least two profiles."),
            (ActionKind::Reset, _) => Ok(Action::Reset),
        }
    }
}

/// Shows the picks of the hotkey being edited. Call after [`show`].
pub fn show_picks(window: &MainWindow, picks: &Picks) {
    use slint::Model;
    let choices = window
        .global::<AppData>()
        .get_profiles()
        .iter()
        .map(|p| ProfileChoice {
            rank: picks.rank(&p.id),
            name: p.name,
            picture: p.picture,
        })
        .collect();
    let form = window.global::<HotkeyForm>();
    form.set_action(picks.kind.index());
    form.set_profiles(model(choices));
}

pub fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

pub fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(date(0), "1 January 1970");
        assert_eq!(date(951_782_400), "29 February 2000");
        assert_eq!(date(1_797_552_000), "18 December 2026");
    }

    #[test]
    fn picks_follow_the_action() {
        let mut picks = Picks::new(Some("a"));
        assert_eq!(
            picks.action(),
            Ok(Action::Toggle(["default".into(), "a".into()]))
        );
        // A third pick replaces the oldest.
        picks.pick("b");
        assert_eq!(picks.action(), Ok(Action::Toggle(["a".into(), "b".into()])));
        picks.kind = ActionKind::Cycle;
        assert_eq!(picks.rank("b"), 3);
        picks.pick("a");
        assert_eq!(
            picks.action(),
            Ok(Action::Cycle(vec!["default".into(), "b".into()]))
        );
        picks.kind = ActionKind::Switch;
        picks.pick("default");
        assert_eq!(picks.action(), Ok(Action::Switch("default".into())));
        picks.kind = ActionKind::Toggle;
        picks.pick("default");
        assert!(picks.action().is_err());
    }

    #[test]
    fn effect_in_words() {
        let n = ColorSettings::NEUTRAL;
        assert_eq!(effect(&n), "Close to neutral");
        let tarkov = ColorSettings {
            vibrance: 80,
            gamma: 1.7,
            ..n
        };
        assert_eq!(effect(&tarkov), "Brighter shadows and stronger colors");
    }
}
