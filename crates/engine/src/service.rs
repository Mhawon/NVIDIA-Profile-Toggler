//! The engine thread: owns the [`Engine`], the app's files and the crash-recovery
//! session, and turns commands (hotkeys, tray, UI, system events) into display changes.
//!
//! It knows nothing about Windows or the UI: everything it needs from the outside goes
//! through [`Hooks`], which keeps it testable with the mock backend.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use std::collections::HashSet;

use npt_core::{
    Action, Baseline, ColorSettings, Config, DEFAULT_PROFILE, Displays, Hotkey, HotkeyBinding,
    Profile, Session, Settings, legacy, store,
};
use npt_display::{ColorBackend, DisplayInfo};

use crate::{DisplaySnapshot, Engine, EngineError, baseline_from_snapshot, neutral_baseline};

/// Wait after a display change, resume or unlock before re-applying: these come in
/// bursts and drivers may not be ready right away.
pub const GUARD_DELAY: Duration = Duration::from_millis(1500);
/// How often the config file is checked for outside edits.
const CONFIG_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// The files the service reads and writes.
#[derive(Debug, Clone)]
pub struct Files {
    pub config: PathBuf,
    pub default: PathBuf,
    pub session: PathBuf,
    /// The legacy app's `config.json`, imported on first run if present.
    pub legacy_config: Option<PathBuf>,
}

/// What the user picked on the setup screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultChoice {
    /// What the displays show now.
    Current,
    /// Driver default vibrance and a linear curve.
    DriverDefaults,
}

pub enum Command {
    /// A registered hotkey was pressed: index in the list sent as `generation`.
    Hotkey {
        generation: u32,
        index: usize,
    },
    /// Outcome of registering the hotkeys, one entry per hotkey.
    HotkeysRegistered {
        generation: u32,
        results: Vec<Result<(), String>>,
    },
    Apply(String),
    DisplaysChanged,
    /// Resume from sleep or session unlock.
    Wake,
    /// Opens the setup screen with a fresh snapshot.
    BeginSetup,
    ValidateDefault(DefaultChoice),
    CancelSetup,
    ReloadConfig,
    UpdateSettings(Settings),
    /// Creates (`original: None`) or updates a profile. Replies with its id, or why not.
    SaveProfile {
        original: Option<String>,
        name: String,
        color: ColorSettings,
        displays: Displays,
        reply: Sender<Result<String, String>>,
    },
    /// Deletes a profile and the hotkeys that need it.
    DeleteProfile {
        id: String,
        reply: Sender<Result<(), String>>,
    },
    /// Creates (`original: None`) or replaces the hotkey bound to `original`.
    SaveHotkey {
        original: Option<Hotkey>,
        binding: HotkeyBinding,
        reply: Sender<Result<(), String>>,
    },
    DeleteHotkey {
        keys: Hotkey,
        reply: Sender<Result<(), String>>,
    },
    /// Shows unsaved settings on screen while a profile is edited. Bursts (slider
    /// drags) are coalesced: only the latest is applied.
    Preview {
        color: ColorSettings,
        displays: Displays,
    },
    /// Puts back what was on screen before the preview.
    EndPreview,
    /// Releases the global hotkeys (true) while a new one is being captured, so that
    /// pressing an existing combination reaches the window instead of firing.
    SuspendHotkeys(bool),
    /// Restores the default if the settings ask for it, marks the session as closed
    /// cleanly, then replies and stops the thread.
    Shutdown(Sender<()>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProfileStatus {
    pub id: String,
    pub name: String,
    /// e.g. "Vibrance 90 · Brightness 55% · Contrast 70% · Gamma 2.80".
    pub summary: String,
    pub color: ColorSettings,
    pub displays: Displays,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HotkeyStatus {
    pub binding: HotkeyBinding,
    pub keys: String,
    pub action: String,
    /// Why it could not be registered; `None` once registered.
    pub error: Option<String>,
    /// Registration result not known yet.
    pub pending: bool,
}

/// Everything the UI and tray show. Sent whole after every change.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub active: Option<String>,
    pub active_name: String,
    pub profiles: Vec<ProfileStatus>,
    pub hotkeys: Vec<HotkeyStatus>,
    pub displays: Vec<DisplayInfo>,
    pub settings: Settings,
    pub has_default: bool,
    /// The validated default, to picture it.
    pub baseline: Option<Baseline>,
    pub needs_setup: bool,
    /// Present while the setup screen is open.
    pub setup: Option<Vec<DisplaySnapshot>>,
    /// Problems in the config file.
    pub problems: Vec<String>,
    /// Latest noteworthy event (recovery, apply problems…), for a status line.
    pub message: Option<String>,
    /// The engine could not start.
    pub fatal: Option<String>,
}

/// The service's connection to the rest of the app.
pub trait Hooks: Send + 'static {
    fn status(&self, status: &Status);
    /// Replace the registered global hotkeys; answer with [`Command::HotkeysRegistered`].
    /// Presses and results carry `generation` back, so stale ones can be told apart.
    fn register_hotkeys(&self, generation: u32, hotkeys: Vec<Hotkey>);
    /// Settings were loaded or changed (e.g. to sync "start with Windows").
    fn settings_changed(&self, settings: &Settings);
}

/// Handle to the running service.
#[derive(Clone)]
pub struct ServiceHandle {
    tx: Sender<Command>,
}

impl ServiceHandle {
    pub fn send(&self, command: Command) {
        // The thread only stops on shutdown, after which commands are moot.
        let _ = self.tx.send(command);
    }

    /// Shuts down and waits (at most `timeout`) for the default to be restored.
    pub fn shutdown(&self, timeout: Duration) -> bool {
        let (tx, rx) = mpsc::channel();
        self.send(Command::Shutdown(tx));
        rx.recv_timeout(timeout).is_ok()
    }

    pub fn sender(&self) -> Sender<Command> {
        self.tx.clone()
    }
}

/// Creates the command channel ahead of the thread, so that event sources can be wired
/// to the handle before the service starts (see [`spawn_on`]).
pub fn channel() -> (ServiceHandle, Receiver<Command>) {
    let (tx, rx) = mpsc::channel();
    (ServiceHandle { tx }, rx)
}

/// Starts the service thread. The backend is created on that thread, so it need not be `Send`.
pub fn spawn<B, F, H>(make_backend: F, files: Files, hooks: H) -> std::io::Result<ServiceHandle>
where
    B: ColorBackend + 'static,
    F: FnOnce() -> B + Send + 'static,
    H: Hooks,
{
    let (handle, rx) = channel();
    spawn_on(rx, make_backend, files, hooks)?;
    Ok(handle)
}

/// Like [`spawn`], with a channel made by [`channel`].
pub fn spawn_on<B, F, H>(
    rx: Receiver<Command>,
    make_backend: F,
    files: Files,
    hooks: H,
) -> std::io::Result<()>
where
    B: ColorBackend + 'static,
    F: FnOnce() -> B + Send + 'static,
    H: Hooks,
{
    std::thread::Builder::new()
        .name("engine".into())
        .spawn(move || run(make_backend(), files, hooks, rx))?;
    Ok(())
}

/// Runs the service on the current thread until [`Command::Shutdown`] or until every sender is gone.
pub fn run<B: ColorBackend, H: Hooks>(backend: B, files: Files, hooks: H, rx: Receiver<Command>) {
    let mut service = match Service::start(backend, files, hooks) {
        Ok(service) => service,
        Err((hooks, message)) => {
            tracing::error!("cannot start: {message}");
            hooks.status(&Status {
                fatal: Some(message),
                ..Default::default()
            });
            // Still answer shutdown requests so the app can quit cleanly.
            while let Ok(command) = rx.recv() {
                if let Command::Shutdown(reply) = command {
                    let _ = reply.send(());
                    return;
                }
            }
            return;
        }
    };
    // A command read ahead while coalescing previews.
    let mut next: Option<Command> = None;
    loop {
        let timeout = service
            .next_deadline()
            .saturating_duration_since(Instant::now());
        let received = match next.take() {
            Some(command) => Ok(command),
            None => rx.recv_timeout(timeout),
        };
        let received = match received {
            Ok(mut latest @ Command::Preview { .. }) => {
                loop {
                    match rx.try_recv() {
                        Ok(command @ Command::Preview { .. }) => latest = command,
                        Ok(other) => {
                            next = Some(other);
                            break;
                        }
                        Err(_) => break,
                    }
                }
                Ok(latest)
            }
            other => other,
        };
        match received {
            Ok(Command::Shutdown(reply)) => {
                service.shutdown();
                let _ = reply.send(());
                return;
            }
            Ok(command) => service.handle(command),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                service.shutdown();
                return;
            }
        }
        service.on_timers();
    }
}

struct Service<B: ColorBackend, H: Hooks> {
    engine: Engine<B>,
    files: Files,
    hooks: H,
    session: Session,
    /// Bindings as last sent for registration: hotkey indices refer to this list.
    registered: Vec<HotkeyBinding>,
    generation: u32,
    hotkey_results: Option<Vec<Result<(), String>>>,
    setup: Option<Vec<DisplaySnapshot>>,
    problems: Vec<String>,
    message: Option<String>,
    guard_at: Option<Instant>,
    previewing: bool,
    hotkeys_suspended: bool,
    refresh_displays: bool,
    poll_at: Option<Instant>,
    config_mtime: Option<SystemTime>,
    config_check_at: Instant,
}

impl<B: ColorBackend, H: Hooks> Service<B, H> {
    fn start(backend: B, files: Files, hooks: H) -> Result<Self, (H, String)> {
        let mut notes = Vec::new();
        let config = load_config(&files, &mut notes);
        let baseline = match store::load::<Baseline>(&files.default) {
            Ok(b) => b,
            Err(e) => {
                notes.push(format!("{e}: please run the setup again"));
                None
            }
        };
        let session = store::load::<Session>(&files.session)
            .ok()
            .flatten()
            .unwrap_or_default();

        let engine = match Engine::new(backend, config, baseline) {
            Ok(engine) => engine,
            Err(e) => return Err((hooks, format!("cannot read the displays: {e}"))),
        };
        let mut service = Self {
            engine,
            config_mtime: mtime(&files.config),
            files,
            hooks,
            session,
            registered: Vec::new(),
            generation: 0,
            hotkey_results: None,
            setup: None,
            problems: Vec::new(),
            message: None,
            guard_at: None,
            previewing: false,
            hotkeys_suspended: false,
            refresh_displays: false,
            poll_at: None,
            config_check_at: Instant::now() + CONFIG_CHECK_INTERVAL,
        };

        if service.session.needs_recovery() && service.engine.baseline().is_some() {
            let previous = service.session.active.clone().unwrap_or_default();
            match service.engine.apply(DEFAULT_PROFILE) {
                Ok(_) => notes.push(format!(
                    "The app did not close properly while \"{previous}\" was applied: Default restored."
                )),
                Err(e) => notes.push(format!("Could not restore Default after an unclean exit: {e}")),
            }
        }
        service.session.running = true;
        service.session.active = service.engine.active().map(str::to_owned);
        service.save_session();

        service.config_changed();
        if service.engine.needs_setup() {
            service.begin_setup();
        }
        if !notes.is_empty() {
            for note in &notes {
                tracing::warn!("{note}");
            }
            service.message = Some(notes.join("\n"));
        }
        service.publish();
        Ok(service)
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Hotkey { generation, .. } if generation != self.generation => {
                tracing::info!("ignoring a hotkey from a previous configuration");
                return;
            }
            Command::Hotkey { index, .. } => match self.registered.get(index) {
                Some(binding) => {
                    let action = binding.action.clone();
                    tracing::info!("hotkey {}", binding.keys);
                    let result = self.engine.run(&action);
                    self.after_apply(result);
                }
                None => tracing::warn!("hotkey {index} is not registered anymore"),
            },
            Command::HotkeysRegistered { generation, .. } if generation != self.generation => {
                return;
            }
            Command::HotkeysRegistered { results, .. } => {
                for (binding, result) in self.registered.iter().zip(&results) {
                    if let Err(e) = result {
                        tracing::warn!("hotkey {} unavailable: {e}", binding.keys);
                    }
                }
                self.hotkey_results = Some(results);
            }
            Command::Apply(id) => {
                let result = self.engine.apply(&id);
                self.after_apply(result);
            }
            Command::DisplaysChanged => {
                self.refresh_displays = true;
                self.guard_at = Some(Instant::now() + GUARD_DELAY);
                return;
            }
            Command::Wake => {
                self.guard_at = Some(Instant::now() + GUARD_DELAY);
                return;
            }
            Command::BeginSetup => self.begin_setup(),
            Command::ValidateDefault(choice) => self.validate_default(choice),
            Command::CancelSetup => {
                if self.engine.baseline().is_some() {
                    self.setup = None;
                }
            }
            Command::ReloadConfig => self.reload_config(),
            Command::SaveProfile {
                original,
                name,
                color,
                displays,
                reply,
            } => {
                let result = self.save_profile(original, name, color, displays);
                let _ = reply.send(result);
            }
            Command::DeleteProfile { id, reply } => {
                let result = self.edit_config(|config| {
                    if config.profile(&id).is_none() {
                        return Err(format!("profile \"{id}\" does not exist anymore"));
                    }
                    let removed = config.remove_profile(&id);
                    Ok(match removed.len() {
                        0 => "Profile deleted.".to_owned(),
                        n => format!(
                            "Profile deleted, with {n} hotkey(s) that used it: {}.",
                            removed
                                .iter()
                                .map(|b| b.keys.to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    })
                });
                let _ = reply.send(result.map(|_| ()));
            }
            Command::SaveHotkey {
                original,
                binding,
                reply,
            } => {
                let result = self.edit_config(|config| {
                    if config
                        .hotkeys
                        .iter()
                        .any(|b| b.keys == binding.keys && Some(&b.keys) != original.as_ref())
                    {
                        return Err(format!(
                            "{} is already used by another hotkey",
                            binding.keys
                        ));
                    }
                    match original
                        .as_ref()
                        .and_then(|keys| config.hotkeys.iter_mut().find(|b| &b.keys == keys))
                    {
                        Some(existing) => *existing = binding.clone(),
                        None => config.hotkeys.push(binding.clone()),
                    }
                    Ok(format!("Hotkey {} saved.", binding.keys))
                });
                let _ = reply.send(result.map(|_| ()));
            }
            Command::DeleteHotkey { keys, reply } => {
                let result = self.edit_config(|config| {
                    let before = config.hotkeys.len();
                    config.hotkeys.retain(|b| b.keys != keys);
                    if config.hotkeys.len() == before {
                        return Err(format!("hotkey {keys} does not exist anymore"));
                    }
                    Ok(format!("Hotkey {keys} deleted."))
                });
                let _ = reply.send(result.map(|_| ()));
            }
            Command::Preview { color, displays } => {
                if !self.previewing {
                    self.previewing = true;
                    // A crash while previewing must restore the default at next start.
                    self.session.active = Some("preview".into());
                    self.save_session();
                }
                let applied = self.engine.preview(&color, &displays);
                let problems = applied.problems();
                self.message = (!problems.is_empty()).then(|| problems.join("\n"));
            }
            Command::EndPreview => self.end_preview(),
            Command::SuspendHotkeys(suspend) => {
                self.hotkeys_suspended = suspend;
                self.register_hotkeys();
            }
            Command::UpdateSettings(settings) => self.update_settings(settings),
            Command::Shutdown(_) => unreachable!("handled by the loop"),
        }
        self.publish();
    }

    fn next_deadline(&self) -> Instant {
        [Some(self.config_check_at), self.guard_at, self.poll_at]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(self.config_check_at)
    }

    fn on_timers(&mut self) {
        let now = Instant::now();
        let mut changed = false;

        if now >= self.config_check_at {
            self.config_check_at = now + CONFIG_CHECK_INTERVAL;
            if mtime(&self.files.config) != self.config_mtime {
                tracing::info!("config file changed, reloading");
                self.reload_config();
                changed = true;
            }
        }

        if self.guard_at.is_some_and(|at| now >= at) {
            self.guard_at = None;
            if std::mem::take(&mut self.refresh_displays) {
                let had_setup_need = self.engine.needs_setup();
                if let Err(e) = self.engine.refresh_displays() {
                    tracing::warn!("cannot re-read displays: {e}");
                }
                if self.engine.needs_setup() && !had_setup_need {
                    self.message = Some(
                        "A display that is not part of your Default was connected: run the setup to include it."
                            .into(),
                    );
                }
            }
            if self.engine.config().settings.guard.enabled {
                self.reapply("display change, resume or unlock");
            }
            changed = true;
        }

        if self.poll_at.is_some_and(|at| now >= at) {
            self.reapply("periodic check");
            self.schedule_poll();
            changed = true;
        }

        if changed {
            self.publish();
        }
    }

    fn reapply(&mut self, why: &str) {
        if self.previewing {
            return;
        }
        if let Some(result) = self.engine.reapply() {
            match &result {
                Ok(applied)
                    if applied.displays.iter().any(|(_, r)| {
                        matches!(r.vibrance, npt_display::apply::Outcome::Applied)
                            || matches!(r.curve, npt_display::apply::Outcome::Applied)
                    }) =>
                {
                    tracing::info!("re-applied \"{}\" after {why}", applied.profile);
                }
                _ => {}
            }
            self.after_apply(result);
        }
    }

    fn after_apply(&mut self, result: Result<crate::Applied, EngineError>) {
        match result {
            Ok(applied) => {
                let problems = applied.problems();
                self.message = (!problems.is_empty()).then(|| problems.join("\n"));
            }
            Err(e) => {
                tracing::warn!("{e}");
                self.message = Some(e.to_string());
            }
        }
        let active = self.engine.active().map(str::to_owned);
        if active != self.session.active {
            self.session.active = active;
            self.save_session();
        }
    }

    fn begin_setup(&mut self) {
        // The setup captures what the displays show: take our own profile off first,
        // so that it shows the user's real colors rather than a game profile.
        if self.engine.baseline().is_some()
            && self
                .engine
                .active()
                .is_some_and(|active| active != DEFAULT_PROFILE)
        {
            let result = self.engine.apply(DEFAULT_PROFILE);
            self.after_apply(result);
        }
        if let Err(e) = self.engine.refresh_displays() {
            tracing::warn!("cannot re-read displays: {e}");
        }
        self.setup = Some(self.engine.snapshot());
    }

    fn validate_default(&mut self, choice: DefaultChoice) {
        let now = unix_now();
        let baseline = match (choice, &self.setup) {
            (DefaultChoice::Current, Some(snapshot)) => baseline_from_snapshot(snapshot, now),
            (DefaultChoice::Current, None) => baseline_from_snapshot(&self.engine.snapshot(), now),
            (DefaultChoice::DriverDefaults, _) => neutral_baseline(self.engine.displays(), now),
        };
        if let Err(e) = store::save(&self.files.default, &baseline) {
            tracing::error!("{e}");
            self.message = Some(format!("Could not save your Default: {e}"));
            return;
        }
        tracing::info!(
            "default validated ({choice:?}) for {} display(s)",
            baseline.displays.len()
        );
        self.engine.set_baseline(baseline);
        self.setup = None;
        // Current settings are already on screen; driver defaults need applying.
        let result = self.engine.apply(DEFAULT_PROFILE);
        self.after_apply(result);
        if self.message.is_none() {
            self.message = Some("Default saved.".into());
        }
    }

    fn reload_config(&mut self) {
        self.config_mtime = mtime(&self.files.config);
        match store::read::<Config>(&self.files.config) {
            Ok(Some(Ok(config))) => {
                self.engine.set_config(config);
                self.message = Some("Configuration reloaded.".into());
                self.config_changed();
            }
            Ok(Some(Err(e))) => {
                self.message = Some(format!(
                    "The config file has an error and was not loaded (the previous configuration stays in use):\n{e}"
                ));
            }
            Ok(None) => {
                // Deleted: write the current configuration back.
                self.save_config();
            }
            Err(e) => self.message = Some(e.to_string()),
        }
    }

    fn update_settings(&mut self, settings: Settings) {
        // Pick up outside edits first so that saving does not overwrite them.
        let mut config = match store::read::<Config>(&self.files.config) {
            Ok(Some(Ok(config))) => config,
            _ => self.engine.config().clone(),
        };
        config.settings = settings;
        self.engine.set_config(config);
        self.save_config();
        self.config_changed();
    }

    /// Re-validates and re-registers after the configuration changed.
    fn config_changed(&mut self) {
        let config = self.engine.config();
        self.problems = config.problems();
        self.registered = config.hotkeys.clone();
        self.hooks.settings_changed(&config.settings);
        self.register_hotkeys();
        self.schedule_poll();
    }

    fn register_hotkeys(&mut self) {
        self.hotkey_results = None;
        self.generation = self.generation.wrapping_add(1);
        let keys = if self.hotkeys_suspended {
            Vec::new()
        } else {
            self.registered.iter().map(|b| b.keys.clone()).collect()
        };
        self.hooks.register_hotkeys(self.generation, keys);
    }

    fn end_preview(&mut self) {
        if !std::mem::take(&mut self.previewing) {
            return;
        }
        if let Some(result) = self.engine.end_preview() {
            self.after_apply(result);
        }
        self.session.active = self.engine.active().map(str::to_owned);
        self.save_session();
    }

    fn save_profile(
        &mut self,
        original: Option<String>,
        name: String,
        color: ColorSettings,
        displays: Displays,
    ) -> Result<String, String> {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err("give the profile a name".into());
        }
        color.validate().map_err(|e| e.to_string())?;
        if matches!(&displays, Displays::Only(ids) if ids.is_empty()) {
            return Err("choose at least one display".into());
        }
        let mut saved_id = String::new();
        self.edit_config(|config| {
            if config
                .profiles
                .iter()
                .any(|p| p.name.eq_ignore_ascii_case(&name) && Some(&p.id) != original.as_ref())
            {
                return Err(format!("a profile named \"{name}\" already exists"));
            }
            match &original {
                Some(id) => {
                    let profile = config
                        .profiles
                        .iter_mut()
                        .find(|p| &p.id == id)
                        .ok_or_else(|| format!("profile \"{id}\" does not exist anymore"))?;
                    profile.name = name.clone();
                    profile.color = color;
                    profile.displays = displays;
                    saved_id = id.clone();
                }
                None => {
                    saved_id = config.new_profile_id(&name);
                    config.profiles.push(Profile {
                        id: saved_id.clone(),
                        name: name.clone(),
                        color,
                        displays,
                    });
                }
            }
            Ok(format!("Profile \"{name}\" saved."))
        })?;
        Ok(saved_id)
    }

    /// Changes the configuration from the UI: starts from the file (to keep outside
    /// edits), refuses changes that would add problems, then saves and applies.
    fn edit_config(
        &mut self,
        change: impl FnOnce(&mut Config) -> Result<String, String>,
    ) -> Result<String, String> {
        let mut config = match store::read::<Config>(&self.files.config) {
            Ok(Some(Ok(config))) => config,
            Ok(Some(Err(e))) => {
                return Err(format!(
                    "config.toml has an error; fix or delete it first so it is not overwritten:\n{e}"
                ));
            }
            Ok(None) => self.engine.config().clone(),
            Err(e) => return Err(e.to_string()),
        };
        let before: HashSet<String> = config.problems().into_iter().collect();
        let message = change(&mut config)?;
        let added: Vec<String> = config
            .problems()
            .into_iter()
            .filter(|p| !before.contains(p))
            .collect();
        if !added.is_empty() {
            return Err(capitalize(&added.join("\n")));
        }
        self.engine.set_config(config);
        self.save_config();
        self.config_changed();
        self.message = Some(message.clone());
        Ok(message)
    }

    fn schedule_poll(&mut self) {
        let poll_ms = self.engine.config().settings.guard.poll_ms;
        self.poll_at = (self.engine.config().settings.guard.enabled && poll_ms > 0)
            .then(|| Instant::now() + Duration::from_millis(poll_ms.max(250).into()));
    }

    fn shutdown(&mut self) {
        self.end_preview();
        let restore = self.engine.config().settings.restore_default_on_exit
            && self.engine.baseline().is_some()
            && self
                .engine
                .active()
                .is_some_and(|active| active != DEFAULT_PROFILE);
        if restore {
            tracing::info!("restoring Default before exit");
            let result = self.engine.apply(DEFAULT_PROFILE);
            self.after_apply(result);
        }
        self.session.running = false;
        self.session.active = self.engine.active().map(str::to_owned);
        self.save_session();
    }

    fn save_session(&mut self) {
        if let Err(e) = store::save(&self.files.session, &self.session) {
            tracing::warn!("cannot save the session: {e}");
        }
    }

    fn save_config(&mut self) {
        if let Err(e) = store::save(&self.files.config, self.engine.config()) {
            tracing::error!("{e}");
            self.message = Some(format!("Could not save the configuration: {e}"));
        }
        self.config_mtime = mtime(&self.files.config);
    }

    fn publish(&self) {
        let config = self.engine.config();
        let name_of = |id: &str| -> String {
            if id == DEFAULT_PROFILE {
                "Default".into()
            } else {
                config
                    .profile(id)
                    .map_or_else(|| format!("\"{id}\" (missing)"), |p| p.name.clone())
            }
        };
        let status = Status {
            active: self.engine.active().map(str::to_owned),
            active_name: self.engine.active().map_or_else(String::new, name_of),
            profiles: config
                .profiles
                .iter()
                .map(|p| ProfileStatus {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    summary: summary(&p.color),
                    color: p.color,
                    displays: p.displays.clone(),
                })
                .collect(),
            hotkeys: self
                .registered
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let result = self.hotkey_results.as_ref().and_then(|r| r.get(i));
                    HotkeyStatus {
                        binding: b.clone(),
                        keys: b.keys.to_string(),
                        action: describe(&b.action, &name_of),
                        error: result.and_then(|r| r.clone().err()),
                        pending: result.is_none(),
                    }
                })
                .collect(),
            displays: self.engine.displays().to_vec(),
            settings: config.settings.clone(),
            has_default: self.engine.baseline().is_some(),
            baseline: self.engine.baseline().cloned(),
            needs_setup: self.engine.needs_setup(),
            setup: self.setup.clone(),
            problems: self.problems.clone(),
            message: self.message.clone(),
            fatal: None,
        };
        self.hooks.status(&status);
    }
}

/// e.g. "Vibrance 90 · Brightness 55% · Contrast 70% · Gamma 2.80".
pub fn summary(color: &ColorSettings) -> String {
    format!(
        "Vibrance {} · Brightness {:.0}% · Contrast {:.0}% · Gamma {:.2}",
        color.vibrance,
        color.brightness * 100.0,
        color.contrast * 100.0,
        color.gamma
    )
}

/// Human-readable action, e.g. "Toggle between Default and Tarkov".
pub fn describe(action: &Action, name_of: &dyn Fn(&str) -> String) -> String {
    match action {
        Action::Switch(p) => format!("Switch to {}", name_of(p)),
        Action::Toggle([a, b]) => format!("Toggle between {} and {}", name_of(a), name_of(b)),
        Action::Cycle(list) => format!(
            "Cycle {}",
            list.iter()
                .map(|p| name_of(p))
                .collect::<Vec<_>>()
                .join(" → ")
        ),
        Action::Reset => "Reset to Default".into(),
    }
}

/// Loads the config; on first run, imports the legacy one or writes defaults.
fn load_config(files: &Files, notes: &mut Vec<String>) -> Config {
    match store::load::<Config>(&files.config) {
        Ok(Some(config)) => return config,
        Ok(None) => {}
        Err(e) => {
            notes.push(format!("{e}. Starting with an empty configuration."));
            let config = Config::default();
            let _ = store::save(&files.config, &config);
            return config;
        }
    }
    let mut config = Config::default();
    if let Some(legacy_path) = &files.legacy_config
        && let Ok(json) = std::fs::read_to_string(legacy_path)
    {
        match legacy::import(&json) {
            Ok(imported) => {
                tracing::info!("imported {}", legacy_path.display());
                notes.push(format!(
                    "Imported {} profile(s) and {} hotkey(s) from the previous app's config.json.",
                    imported.config.profiles.len(),
                    imported.config.hotkeys.len()
                ));
                notes.extend(imported.warnings.iter().map(|w| capitalize(w)));
                config = imported.config;
            }
            Err(e) => notes.push(format!("Could not import {}: {e}", legacy_path.display())),
        }
    }
    if let Err(e) = store::save(&files.config, &config) {
        notes.push(format!("Could not save the configuration: {e}"));
    }
    config
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

fn mtime(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use npt_display::DisplayId;
    use npt_display::mock::MockBackend;

    use super::*;

    #[derive(Clone, Default)]
    struct Recorder {
        statuses: Arc<Mutex<Vec<Status>>>,
        registered: Arc<Mutex<Vec<Vec<Hotkey>>>>,
    }

    impl Hooks for Recorder {
        fn status(&self, status: &Status) {
            self.statuses.lock().unwrap().push(status.clone());
        }
        fn register_hotkeys(&self, _generation: u32, hotkeys: Vec<Hotkey>) {
            self.registered.lock().unwrap().push(hotkeys);
        }
        fn settings_changed(&self, _: &Settings) {}
    }

    impl Recorder {
        fn last(&self) -> Status {
            self.statuses.lock().unwrap().last().cloned().unwrap()
        }
    }

    const CONFIG: &str = r#"
version = 1

[[profiles]]
id = "tarkov"
name = "Tarkov"
vibrance = 90
brightness = 0.55
contrast = 0.7
gamma = 2.8

[[hotkeys]]
keys = "Ctrl+F3"
action = { toggle = ["default", "tarkov"] }
"#;

    fn files(dir: &std::path::Path) -> Files {
        Files {
            config: dir.join("config.toml"),
            default: dir.join("default.toml"),
            session: dir.join("session.toml"),
            legacy_config: Some(dir.join("config.json")),
        }
    }

    fn backend() -> MockBackend {
        MockBackend::default()
            .with_nvidia_display("acer")
            .with_nvidia_display("pgn")
    }

    fn start(dir: &std::path::Path) -> (Service<MockBackend, Recorder>, Recorder) {
        let recorder = Recorder::default();
        let service = Service::start(backend(), files(dir), recorder.clone())
            .unwrap_or_else(|(_, e)| panic!("{e}"));
        (service, recorder)
    }

    #[test]
    fn first_run_opens_setup_and_writes_config() {
        let dir = tempfile::tempdir().unwrap();
        let (_service, rec) = start(dir.path());
        let status = rec.last();
        assert!(status.needs_setup);
        assert_eq!(status.setup.as_ref().map(Vec::len), Some(2));
        assert!(dir.path().join("config.toml").exists());
        let session: Session = store::load(&dir.path().join("session.toml"))
            .unwrap()
            .unwrap();
        assert!(session.running);
    }

    #[test]
    fn first_run_imports_legacy_config() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../core/tests/data/legacy_config.json"
            ),
            dir.path().join("config.json"),
        )
        .unwrap();
        let (_service, rec) = start(dir.path());
        let status = rec.last();
        assert!(status.profiles.iter().any(|p| p.id == "tarkov"));
        assert!(status.message.unwrap().contains("Imported"));
        assert_eq!(rec.registered.lock().unwrap()[0].len(), 2);
    }

    #[test]
    fn hotkey_toggle_validate_and_clean_shutdown() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), CONFIG).unwrap();
        let (mut service, rec) = start(dir.path());
        service.handle(Command::ValidateDefault(DefaultChoice::Current));
        assert!(!rec.last().needs_setup);
        assert!(rec.last().setup.is_none());

        service.handle(Command::HotkeysRegistered {
            generation: service.generation,
            results: vec![Ok(())],
        });
        assert_eq!(
            rec.last().hotkeys[0].action,
            "Toggle between Default and Tarkov"
        );
        assert!(!rec.last().hotkeys[0].pending);

        service.handle(Command::Hotkey {
            generation: service.generation.wrapping_sub(1),
            index: 0,
        });
        assert_eq!(
            rec.last().active.as_deref(),
            Some(DEFAULT_PROFILE),
            "stale press ignored"
        );
        service.handle(Command::Hotkey {
            generation: service.generation,
            index: 0,
        });
        assert_eq!(rec.last().active.as_deref(), Some("tarkov"));
        let session: Session = store::load(&dir.path().join("session.toml"))
            .unwrap()
            .unwrap();
        assert!(session.needs_recovery(), "a crash now must restore Default");

        service.shutdown();
        assert_eq!(service.engine.active(), Some(DEFAULT_PROFILE));
        let session: Session = store::load(&dir.path().join("session.toml"))
            .unwrap()
            .unwrap();
        assert!(!session.running);
    }

    #[test]
    fn restart_after_crash_restores_default() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), CONFIG).unwrap();
        {
            let (mut service, _) = start(dir.path());
            service.handle(Command::ValidateDefault(DefaultChoice::DriverDefaults));
            service.handle(Command::Apply("tarkov".into()));
            // Dropped without shutdown: a crash.
        }
        let (service, rec) = start(dir.path());
        assert_eq!(service.engine.active(), Some(DEFAULT_PROFILE));
        assert!(rec.last().message.unwrap().contains("Default restored"));
    }

    #[test]
    fn setup_takes_the_profile_off_first() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), CONFIG).unwrap();
        let (mut service, rec) = start(dir.path());
        service.handle(Command::ValidateDefault(DefaultChoice::Current));
        service.handle(Command::Apply("tarkov".into()));
        service.handle(Command::BeginSetup);
        let setup = rec.last().setup.unwrap();
        assert!(setup.iter().all(|s| s.vibrance == Some(50)));
        assert_eq!(service.engine.active(), Some(DEFAULT_PROFILE));
    }

    #[test]
    fn broken_edit_keeps_previous_config_and_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), CONFIG).unwrap();
        let (mut service, rec) = start(dir.path());
        std::fs::write(dir.path().join("config.toml"), "version = [oops").unwrap();
        service.handle(Command::ReloadConfig);
        assert!(rec.last().message.unwrap().contains("not loaded"));
        assert_eq!(rec.last().profiles.len(), 1);
        assert!(
            dir.path().join("config.toml").exists(),
            "the user's file stays where it is"
        );
    }

    #[test]
    fn settings_update_keeps_outside_edits() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), "version = 1\n").unwrap();
        let (mut service, _) = start(dir.path());
        std::fs::write(dir.path().join("config.toml"), CONFIG).unwrap();
        let settings = Settings {
            start_hidden: true,
            ..Default::default()
        };
        service.handle(Command::UpdateSettings(settings));
        let saved: Config = store::load(&dir.path().join("config.toml"))
            .unwrap()
            .unwrap();
        assert!(saved.settings.start_hidden);
        assert_eq!(saved.profiles.len(), 1);
    }

    #[test]
    fn display_change_reapplies_after_delay() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), CONFIG).unwrap();
        let (mut service, _) = start(dir.path());
        service.handle(Command::ValidateDefault(DefaultChoice::Current));
        service.handle(Command::Apply("tarkov".into()));
        // Something else (a game, a driver reset) puts vibrance back.
        service
            .engine
            .backend
            .write_vibrance(&DisplayId("acer".into()), 50)
            .unwrap();
        service.handle(Command::DisplaysChanged);
        service.on_timers();
        assert_eq!(
            service
                .engine
                .backend
                .read_vibrance(&DisplayId("acer".into()))
                .unwrap(),
            50,
            "not before the delay"
        );
        service.guard_at = Some(Instant::now());
        service.on_timers();
        assert_eq!(
            service
                .engine
                .backend
                .read_vibrance(&DisplayId("acer".into()))
                .unwrap(),
            90
        );
    }

    fn ask<T>(
        service: &mut Service<MockBackend, Recorder>,
        make: impl FnOnce(Sender<T>) -> Command,
    ) -> T {
        let (tx, rx) = mpsc::channel();
        service.handle(make(tx));
        rx.recv().unwrap()
    }

    #[test]
    fn create_edit_and_delete_profiles_and_hotkeys() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), CONFIG).unwrap();
        let (mut service, rec) = start(dir.path());
        let color = ColorSettings {
            vibrance: 70,
            ..ColorSettings::NEUTRAL
        };

        let id = ask(&mut service, |reply| Command::SaveProfile {
            original: None,
            name: "Hunt: Showdown".into(),
            color,
            displays: Displays::Only(vec!["acer".into()]),
            reply,
        })
        .unwrap();
        assert_eq!(id, "hunt-showdown");
        let duplicate = ask(&mut service, |reply| Command::SaveProfile {
            original: None,
            name: "tarkov".into(),
            color,
            displays: Displays::All,
            reply,
        });
        assert!(duplicate.unwrap_err().contains("already exists"));

        // Renaming keeps the id, so hotkeys keep working.
        ask(&mut service, |reply| Command::SaveProfile {
            original: Some(id.clone()),
            name: "Hunt".into(),
            color,
            displays: Displays::All,
            reply,
        })
        .unwrap();

        let binding = HotkeyBinding {
            keys: "Ctrl+F7".parse().unwrap(),
            action: Action::Switch(id.clone()),
        };
        ask(&mut service, |reply| Command::SaveHotkey {
            original: None,
            binding: binding.clone(),
            reply,
        })
        .unwrap();
        let taken = ask(&mut service, |reply| Command::SaveHotkey {
            original: None,
            binding: HotkeyBinding {
                keys: "Ctrl+F3".parse().unwrap(),
                action: Action::Reset,
            },
            reply,
        });
        assert!(taken.unwrap_err().contains("already used"));
        let bad = ask(&mut service, |reply| Command::SaveHotkey {
            original: Some(binding.keys.clone()),
            binding: HotkeyBinding {
                keys: binding.keys.clone(),
                action: Action::Toggle([id.clone(), id.clone()]),
            },
            reply,
        });
        assert!(bad.unwrap_err().contains("with itself"));

        let saved: Config = store::load(&dir.path().join("config.toml"))
            .unwrap()
            .unwrap();
        assert_eq!(saved.profile(&id).unwrap().name, "Hunt");
        assert_eq!(saved.hotkeys.len(), 2);
        assert_eq!(rec.registered.lock().unwrap().last().unwrap().len(), 2);

        ask(&mut service, |reply| Command::DeleteProfile {
            id: id.clone(),
            reply,
        })
        .unwrap();
        let saved: Config = store::load(&dir.path().join("config.toml"))
            .unwrap()
            .unwrap();
        assert!(saved.profile(&id).is_none());
        assert_eq!(
            saved.hotkeys.len(),
            1,
            "the hotkey that needed it went with it"
        );
        assert!(rec.last().message.unwrap().contains("Ctrl+F7"));

        ask(&mut service, |reply| Command::DeleteHotkey {
            keys: "Ctrl+F3".parse().unwrap(),
            reply,
        })
        .unwrap();
        assert!(rec.last().hotkeys.is_empty());
    }

    #[test]
    fn editing_refuses_to_overwrite_a_broken_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), CONFIG).unwrap();
        let (mut service, _) = start(dir.path());
        std::fs::write(dir.path().join("config.toml"), "oops = [").unwrap();
        let result = ask(&mut service, |reply| Command::DeleteHotkey {
            keys: "Ctrl+F3".parse().unwrap(),
            reply,
        });
        assert!(result.unwrap_err().contains("fix or delete it"));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("config.toml")).unwrap(),
            "oops = ["
        );
    }

    #[test]
    fn preview_then_back_to_active_profile() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), CONFIG).unwrap();
        let (mut service, _) = start(dir.path());
        service.handle(Command::ValidateDefault(DefaultChoice::Current));
        service.handle(Command::Apply("tarkov".into()));
        let acer = DisplayId("acer".into());

        service.handle(Command::Preview {
            color: ColorSettings {
                vibrance: 20,
                ..ColorSettings::NEUTRAL
            },
            displays: Displays::All,
        });
        assert_eq!(service.engine.backend.read_vibrance(&acer).unwrap(), 20);
        assert_eq!(service.engine.active(), Some("tarkov"));
        let session: Session = store::load(&dir.path().join("session.toml"))
            .unwrap()
            .unwrap();
        assert!(
            session.needs_recovery(),
            "a crash while previewing restores Default"
        );

        service.handle(Command::EndPreview);
        assert_eq!(service.engine.backend.read_vibrance(&acer).unwrap(), 90);
    }

    #[test]
    fn previews_are_coalesced() {
        let dir = tempfile::tempdir().unwrap();
        let (handle, rx) = channel();
        for vibrance in [10, 20, 30] {
            handle.send(Command::Preview {
                color: ColorSettings {
                    vibrance,
                    ..ColorSettings::NEUTRAL
                },
                displays: Displays::All,
            });
        }
        let rec = Recorder::default();
        let files = files(dir.path());
        let thread_rec = rec.clone();
        let thread = std::thread::spawn(move || run(backend(), files, thread_rec, rx));
        assert!(handle.shutdown(Duration::from_secs(5)));
        thread.join().unwrap();
        // Startup status, one preview, shutdown: the two older previews were skipped.
        assert_eq!(rec.statuses.lock().unwrap().len(), 2);
    }

    #[test]
    fn hotkeys_can_be_suspended_for_capture() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), CONFIG).unwrap();
        let (mut service, rec) = start(dir.path());
        service.handle(Command::SuspendHotkeys(true));
        assert!(rec.registered.lock().unwrap().last().unwrap().is_empty());
        service.handle(Command::SuspendHotkeys(false));
        assert_eq!(rec.registered.lock().unwrap().last().unwrap().len(), 1);
    }

    #[test]
    fn thread_shutdown_replies() {
        let dir = tempfile::tempdir().unwrap();
        let handle = spawn(backend, files(dir.path()), Recorder::default()).unwrap();
        handle.send(Command::Apply("nope".into()));
        assert!(handle.shutdown(Duration::from_secs(5)));
    }
}
