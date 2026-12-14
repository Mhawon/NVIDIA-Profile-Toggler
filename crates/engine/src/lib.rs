//! The engine owns the display color state.
//!
//! It is driven from a single thread: hotkeys, tray, UI and system notifications send
//! it commands rather than touching displays themselves, so nothing can race.

pub mod service;

use npt_core::{
    Action, Baseline, ColorSettings, Config, DEFAULT_PROFILE, DisplayBaseline, Displays, GammaRamp,
    StoredRamp,
};
use npt_display::apply::{self, ApplyReport, Outcome};
use npt_display::{BackendError, ColorBackend, DisplayInfo};

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("unknown profile \"{0}\"")]
    UnknownProfile(String),
    #[error("no default has been validated yet: run the setup first")]
    NoDefault,
    #[error("this action has no profile to apply")]
    NothingToApply,
    #[error(transparent)]
    Backend(#[from] BackendError),
}

/// Result of applying a profile (or the default) to every targeted display.
#[derive(Debug, Clone)]
pub struct Applied {
    pub profile: String,
    pub displays: Vec<(DisplayInfo, ApplyReport)>,
}

impl Applied {
    pub fn is_ok(&self) -> bool {
        self.displays.iter().all(|(_, r)| r.is_ok())
    }

    /// One line per problem, for notifications and logs.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (display, report) in &self.displays {
            for (what, outcome) in [("vibrance", &report.vibrance), ("curve", &report.curve)] {
                match outcome {
                    Outcome::Rejected(why) | Outcome::Failed(why) => {
                        out.push(format!("{}: {what} {why}", display.name));
                    }
                    _ => {}
                }
            }
        }
        out
    }
}

/// What a display looks like right now, shown by the setup screen.
#[derive(Debug, Clone)]
pub struct DisplaySnapshot {
    pub info: DisplayInfo,
    pub vibrance: Option<i32>,
    pub ramp: Option<GammaRamp>,
}

pub struct Engine<B: ColorBackend> {
    backend: B,
    config: Config,
    baseline: Option<Baseline>,
    displays: Vec<DisplayInfo>,
    /// Profile ID last applied by us (`DEFAULT_PROFILE` for the default).
    active: Option<String>,
}

impl<B: ColorBackend> Engine<B> {
    pub fn new(
        backend: B,
        config: Config,
        baseline: Option<Baseline>,
    ) -> Result<Self, EngineError> {
        let mut engine = Self {
            backend,
            config,
            baseline,
            displays: Vec::new(),
            active: None,
        };
        engine.refresh_displays()?;
        Ok(engine)
    }

    /// Re-enumerates displays; call it when the display configuration changes.
    pub fn refresh_displays(&mut self) -> Result<&[DisplayInfo], EngineError> {
        self.displays = self.backend.displays()?;
        Ok(&self.displays)
    }

    pub fn displays(&self) -> &[DisplayInfo] {
        &self.displays
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn set_config(&mut self, config: Config) {
        if let Some(active) = &self.active
            && active != DEFAULT_PROFILE
            && config.profile(active).is_none()
        {
            self.active = None;
        }
        self.config = config;
    }

    pub fn baseline(&self) -> Option<&Baseline> {
        self.baseline.as_ref()
    }

    pub fn set_baseline(&mut self, baseline: Baseline) {
        self.baseline = Some(baseline);
    }

    pub fn active(&self) -> Option<&str> {
        self.active.as_deref()
    }

    /// True when no default was validated yet, or a connected display is not part of it.
    pub fn needs_setup(&self) -> bool {
        match &self.baseline {
            None => true,
            Some(b) => self
                .displays
                .iter()
                .any(|d| !b.displays.contains_key(&d.id.0)),
        }
    }

    /// Current state of every display, for the setup screen.
    pub fn snapshot(&mut self) -> Vec<DisplaySnapshot> {
        let infos = self.displays.clone();
        infos
            .into_iter()
            .map(|info| DisplaySnapshot {
                vibrance: info
                    .vibrance
                    .and_then(|_| self.backend.read_vibrance(&info.id).ok()),
                ramp: if info.gamma_ramp {
                    self.backend.read_ramp(&info.id).ok()
                } else {
                    None
                },
                info,
            })
            .collect()
    }

    /// Runs a hotkey action: picks the next profile from the active one, then applies it.
    pub fn run(&mut self, action: &Action) -> Result<Applied, EngineError> {
        let target = action
            .next_profile(self.active.as_deref())
            .ok_or(EngineError::NothingToApply)?
            .to_owned();
        self.apply(&target)
    }

    /// Applies a profile, or the validated default for [`DEFAULT_PROFILE`].
    pub fn apply(&mut self, profile_id: &str) -> Result<Applied, EngineError> {
        let applied = if profile_id == DEFAULT_PROFILE {
            self.apply_default()?
        } else {
            self.apply_profile(profile_id)?
        };
        if applied
            .displays
            .iter()
            .any(|(_, r)| r.vibrance.is_ok() || r.curve.is_ok())
        {
            self.active = Some(applied.profile.clone());
        }
        for problem in applied.problems() {
            tracing::warn!("{problem}");
        }
        Ok(applied)
    }

    /// Re-applies the active profile. Cheap when nothing changed: only differences are written.
    pub fn reapply(&mut self) -> Option<Result<Applied, EngineError>> {
        let active = self.active.clone()?;
        Some(self.apply(&active))
    }

    /// Shows unsaved settings on screen (profile editor). The active profile does not
    /// change: [`Engine::end_preview`] puts it back.
    pub fn preview(&mut self, color: &ColorSettings, targets: &Displays) -> Applied {
        let mut displays = Vec::new();
        for display in self.displays.clone() {
            if targets.includes(&display.id.0) {
                let report = apply::apply(&mut self.backend, &display, color);
                displays.push((display, report));
            }
        }
        Applied {
            profile: "preview".into(),
            displays,
        }
    }

    /// Restores what was on screen before [`Engine::preview`]: the active profile, or
    /// the default when nothing was applied yet.
    pub fn end_preview(&mut self) -> Option<Result<Applied, EngineError>> {
        match self.active.clone() {
            Some(active) => Some(self.apply(&active)),
            None if self.baseline.is_some() => Some(self.apply(DEFAULT_PROFILE)),
            None => None,
        }
    }

    fn apply_profile(&mut self, id: &str) -> Result<Applied, EngineError> {
        let profile = self
            .config
            .profile(id)
            .ok_or_else(|| EngineError::UnknownProfile(id.to_owned()))?
            .clone();
        let mut displays = Vec::new();
        for display in self.displays.clone() {
            if profile.displays.includes(&display.id.0) {
                let report = apply::apply(&mut self.backend, &display, &profile.color);
                displays.push((display, report));
            }
        }
        Ok(Applied {
            profile: profile.id,
            displays,
        })
    }

    fn apply_default(&mut self) -> Result<Applied, EngineError> {
        let baseline = self.baseline.clone().ok_or(EngineError::NoDefault)?;
        let mut displays = Vec::new();
        for display in self.displays.clone() {
            let start = std::time::Instant::now();
            let report = match baseline.displays.get(&display.id.0) {
                Some(entry) => ApplyReport {
                    vibrance: match entry.vibrance {
                        Some(level) => {
                            apply::apply_vibrance_level(&mut self.backend, &display, level)
                        }
                        None => Outcome::Unchanged,
                    },
                    curve: match &entry.ramp {
                        Some(ramp) => {
                            apply::apply_ramp(&mut self.backend, &display, &ramp.to_ramp())
                        }
                        None => Outcome::Unchanged,
                    },
                    elapsed: start.elapsed(),
                },
                None => {
                    let why = "this display is not part of the validated default: run the setup"
                        .to_owned();
                    ApplyReport {
                        vibrance: Outcome::Unsupported(why.clone()),
                        curve: Outcome::Unsupported(why),
                        elapsed: start.elapsed(),
                    }
                }
            };
            displays.push((display, report));
        }
        Ok(Applied {
            profile: DEFAULT_PROFILE.to_owned(),
            displays,
        })
    }
}

/// Builds a default from what the displays show now ("use current settings").
pub fn baseline_from_snapshot(snapshot: &[DisplaySnapshot], validated_at: u64) -> Baseline {
    let mut baseline = Baseline {
        version: 1,
        validated_at,
        ..Default::default()
    };
    for s in snapshot {
        baseline.displays.insert(
            s.info.id.0.clone(),
            DisplayBaseline {
                name: s.info.name.clone(),
                vibrance: s.vibrance,
                ramp: s.ramp.as_ref().map(StoredRamp::from_ramp),
            },
        );
    }
    baseline
}

/// Builds a default from driver defaults: neutral vibrance and a linear curve.
pub fn neutral_baseline(displays: &[DisplayInfo], validated_at: u64) -> Baseline {
    let mut baseline = Baseline {
        version: 1,
        validated_at,
        ..Default::default()
    };
    for d in displays {
        baseline.displays.insert(
            d.id.0.clone(),
            DisplayBaseline {
                name: d.name.clone(),
                vibrance: d.vibrance.map(|r| r.default),
                ramp: d.gamma_ramp.then_some(StoredRamp::Linear),
            },
        );
    }
    baseline
}

#[cfg(test)]
mod tests {
    use super::*;
    use npt_core::{ColorSettings, Displays, HotkeyBinding, Profile};
    use npt_display::DisplayId;
    use npt_display::mock::MockBackend;

    fn config() -> Config {
        let mut c = Config::default();
        c.profiles.push(Profile {
            id: "tarkov".into(),
            name: "Tarkov".into(),
            color: ColorSettings {
                vibrance: 90,
                brightness: 0.55,
                contrast: 0.7,
                gamma: 2.8,
            },
            displays: Displays::All,
        });
        c.profiles.push(Profile {
            id: "left".into(),
            name: "Left only".into(),
            color: ColorSettings {
                vibrance: 70,
                ..ColorSettings::NEUTRAL
            },
            displays: Displays::Only(vec!["acer".into()]),
        });
        c.hotkeys.push(HotkeyBinding {
            keys: "Ctrl+F3".parse().unwrap(),
            action: Action::Toggle(["default".into(), "tarkov".into()]),
        });
        c
    }

    fn engine() -> Engine<MockBackend> {
        let backend = MockBackend::default()
            .with_nvidia_display("acer")
            .with_nvidia_display("pgn");
        Engine::new(backend, config(), None).unwrap()
    }

    fn vibrance(e: &mut Engine<MockBackend>, id: &str) -> i32 {
        e.backend.read_vibrance(&DisplayId(id.into())).unwrap()
    }

    #[test]
    fn setup_is_needed_until_default_is_validated() {
        let mut e = engine();
        assert!(e.needs_setup());
        assert!(matches!(
            e.apply(DEFAULT_PROFILE),
            Err(EngineError::NoDefault)
        ));

        let snap = e.snapshot();
        e.set_baseline(baseline_from_snapshot(&snap, 0));
        assert!(!e.needs_setup());
    }

    #[test]
    fn toggle_goes_to_profile_and_back_to_validated_default() {
        let mut e = engine();
        // The user's screens are at vibrance 90 when they validate the default.
        for id in ["acer", "pgn"] {
            e.backend.write_vibrance(&DisplayId(id.into()), 90).unwrap();
        }
        let snap = e.snapshot();
        e.set_baseline(baseline_from_snapshot(&snap, 0));
        e.apply(DEFAULT_PROFILE).unwrap();

        let toggle = e.config().hotkeys[0].action.clone();
        let applied = e.run(&toggle).unwrap();
        assert_eq!(applied.profile, "tarkov");
        assert!(applied.is_ok(), "{:?}", applied.problems());

        let back = e.run(&toggle).unwrap();
        assert_eq!(back.profile, DEFAULT_PROFILE);
        assert_eq!(
            vibrance(&mut e, "acer"),
            90,
            "default restores the validated level, not 50"
        );
        assert_eq!(
            e.backend.read_ramp(&DisplayId("acer".into())).unwrap(),
            GammaRamp::identity()
        );
    }

    #[test]
    fn profile_targets_only_its_displays() {
        let mut e = engine();
        let applied = e.apply("left").unwrap();
        assert_eq!(applied.displays.len(), 1);
        assert_eq!(vibrance(&mut e, "acer"), 70);
        assert_eq!(vibrance(&mut e, "pgn"), 50);
    }

    #[test]
    fn neutral_default_uses_driver_defaults() {
        let mut e = engine();
        e.apply("tarkov").unwrap();
        let neutral = neutral_baseline(e.displays(), 0);
        e.set_baseline(neutral);
        e.apply(DEFAULT_PROFILE).unwrap();
        assert_eq!(vibrance(&mut e, "pgn"), 50);
    }

    #[test]
    fn new_display_requires_setup_again() {
        let mut e = engine();
        let snap = e.snapshot();
        let mut b = baseline_from_snapshot(&snap, 0);
        b.displays.remove("pgn");
        e.set_baseline(b);
        assert!(e.needs_setup());
        let applied = e.apply(DEFAULT_PROFILE).unwrap();
        let pgn = applied
            .displays
            .iter()
            .find(|(d, _)| d.id.0 == "pgn")
            .unwrap();
        assert!(matches!(pgn.1.vibrance, Outcome::Unsupported(_)));
    }

    #[test]
    fn unknown_profile_and_removed_active_profile() {
        let mut e = engine();
        assert!(matches!(
            e.apply("nope"),
            Err(EngineError::UnknownProfile(_))
        ));
        e.apply("tarkov").unwrap();
        assert_eq!(e.active(), Some("tarkov"));
        let mut c = e.config().clone();
        c.profiles.retain(|p| p.id != "tarkov");
        e.set_config(c);
        assert_eq!(e.active(), None);
        assert!(e.reapply().is_none());
    }
}
