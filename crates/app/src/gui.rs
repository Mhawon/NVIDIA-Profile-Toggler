//! The resident app: window, tray, global hotkeys and system events, all driving the
//! engine service.
//!
//! Threads:
//! - UI thread (here): Slint window and tray. Owns everything that is not `Send`.
//! - `engine`: the [`npt_engine::service`], the only code that touches displays.
//! - `system-events`: hidden window for hotkeys, display changes, resume, unlock, log-off.

mod editors;
mod preview;

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use npt_core::{DEFAULT_PROFILE, Hotkey, Settings};
use npt_display::apply::RAMP_TOLERANCE;
use npt_display::windows::WindowsBackend;
use npt_display::{ColorMode, DisplayInfo};
use npt_engine::DisplaySnapshot;
use npt_engine::service::{self, Command, DefaultChoice, Files, Hooks, ServiceHandle, Status};
use npt_platform::paths::AppPaths;
use npt_platform::windows::{autostart, shell};
use npt_platform::{SingleInstance, SystemEvent, SystemEvents};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::tray::{Tray, TrayAction};
use crate::{DisplayRow, HotkeyRow, MainWindow, ProfileRow, VERSION};

/// Longest wait for the default to be restored when quitting.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// UI-thread state.
struct App {
    window: MainWindow,
    tray: Option<Tray>,
    service: ServiceHandle,
    paths: AppPaths,
    settings: Settings,
    background: bool,
    first_status: bool,
    /// Latest status from the service, for the editors.
    status: Status,
    editor: editors::Editor,
    /// Simulated preview thread, started when first needed.
    preview: Option<preview::Preview>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` with the app state. Skipped (with a log) if the state is already in use
/// higher up the stack, e.g. when a window call re-enters a callback.
fn with_app(f: impl FnOnce(&mut App)) {
    let _ = try_with_app(f);
}

/// Like [`with_app`], returning `f`'s result when it ran.
fn try_with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|app| match app.try_borrow_mut() {
        Ok(mut app) => app.as_mut().map(f),
        Err(_) => {
            tracing::debug!("app state busy, skipping a re-entrant UI call");
            None
        }
    })
}

struct AppHooks {
    events: Arc<SystemEvents>,
}

impl Hooks for AppHooks {
    fn status(&self, status: &Status) {
        let status = status.clone();
        let _ = slint::invoke_from_event_loop(move || with_app(|app| app.update(&status)));
    }

    fn register_hotkeys(&self, generation: u32, hotkeys: Vec<Hotkey>) {
        self.events.register_hotkeys(generation, hotkeys);
    }

    fn settings_changed(&self, settings: &Settings) {
        if let Err(err) = autostart::set(settings.start_with_windows) {
            tracing::warn!("cannot update autostart: {err:#}");
        }
    }
}

pub fn run(background: bool) -> Result<()> {
    let paths = AppPaths::resolve()?;
    crate::logging::init(&paths.logs);
    tracing::info!(
        "starting v{VERSION}{}",
        if paths.portable { " (portable)" } else { "" }
    );

    let Some(instance) = SingleInstance::acquire()? else {
        tracing::info!("already running: asking the other instance to show itself");
        SingleInstance::activate_existing();
        return Ok(());
    };

    let (service, commands) = service::channel();
    let events = {
        let service = service.clone();
        Arc::new(SystemEvents::start(move |event| match event {
            SystemEvent::Hotkey { generation, index } => {
                service.send(Command::Hotkey { generation, index });
            }
            SystemEvent::HotkeysRegistered {
                generation,
                results,
            } => service.send(Command::HotkeysRegistered {
                generation,
                results,
            }),
            SystemEvent::DisplayChanged => service.send(Command::DisplaysChanged),
            SystemEvent::Resumed | SystemEvent::Unlocked => service.send(Command::Wake),
            SystemEvent::EndSession => {
                tracing::info!("Windows is ending the session");
                service.shutdown(SHUTDOWN_TIMEOUT);
            }
        })?)
    };

    let window = MainWindow::new()?;
    window.set_version(VERSION.into());
    connect_callbacks(&window, &service);

    let tray = {
        let service = service.clone();
        // Tray callbacks may come from outside the event loop: hop onto it.
        match Tray::new(move |action| {
            let service = service.clone();
            let _ = slint::invoke_from_event_loop(move || on_tray_action(action, &service));
        }) {
            Ok(tray) => Some(tray),
            Err(err) => {
                // E.g. Explorer not ready yet at logon: keep the app usable through its window.
                tracing::warn!("tray icon unavailable, continuing without it: {err:#}");
                None
            }
        }
    };
    if tray.is_none() {
        window.show()?;
    }

    APP.with_borrow_mut(|app| {
        *app = Some(App {
            window,
            tray,
            service: service.clone(),
            paths: paths.clone(),
            settings: Settings::default(),
            background,
            first_status: true,
            status: Status::default(),
            editor: editors::Editor::None,
            preview: None,
        });
    });

    instance.listen(|| {
        let _ = slint::invoke_from_event_loop(|| with_app(App::show));
    });

    let files = Files {
        config: paths.config.clone(),
        default: paths.default.clone(),
        session: paths.session.clone(),
        legacy_config: std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("config.json"))),
    };
    service::spawn_on(
        commands,
        WindowsBackend::new,
        files,
        AppHooks {
            events: events.clone(),
        },
    )?;

    slint::run_event_loop_until_quit()?;

    // Normally done by `quit`; covers the event loop ending any other way.
    service.shutdown(SHUTDOWN_TIMEOUT);
    APP.with_borrow_mut(|app| *app = None);
    drop(events);
    tracing::info!("stopped");
    Ok(())
}

fn connect_callbacks(window: &MainWindow, service: &ServiceHandle) {
    let s = service.clone();
    window.on_apply(move |id| s.send(Command::Apply(id.into())));
    let s = service.clone();
    window.on_begin_setup(move || s.send(Command::BeginSetup));
    let s = service.clone();
    window.on_use_current(move || s.send(Command::ValidateDefault(DefaultChoice::Current)));
    let s = service.clone();
    window.on_use_driver_defaults(move || {
        s.send(Command::ValidateDefault(DefaultChoice::DriverDefaults));
    });
    let s = service.clone();
    window.on_cancel_setup(move || s.send(Command::CancelSetup));
    window.on_dismiss_message(|| with_app(|app| app.window.set_message("".into())));
    window.on_settings_changed(|| with_app(App::send_settings));
    window.on_edit_config(|| {
        with_app(|app| {
            if let Err(err) = shell::edit_text_file(&app.paths.config) {
                app.window
                    .set_message(format!("Cannot open the config file: {err:#}").into());
            }
        });
    });
    window.on_open_data_folder(|| {
        with_app(|app| {
            let folder = app
                .paths
                .config
                .parent()
                .map(PathBuf::from)
                .unwrap_or_default();
            if let Err(err) = shell::open_folder(&folder) {
                app.window
                    .set_message(format!("Cannot open the folder: {err:#}").into());
            }
        });
    });
    window.on_edit_profile(|id| {
        with_app(|app| app.open_profile_editor(Some(id.into())));
    });
    window.on_new_profile(|| {
        with_app(|app| app.open_profile_editor(None));
    });
    window.on_pe_changed(|| {
        with_app(App::on_profile_changed);
    });
    window.on_pe_display_toggled(|index, on| {
        with_app(|app| app.on_profile_display_toggled(index as usize, on));
    });
    window.on_pe_neutral(|| {
        with_app(App::neutral_profile);
    });
    window.on_pe_save(|| {
        with_app(App::save_profile);
    });
    window.on_pe_delete(|| {
        with_app(App::delete_profile);
    });
    window.on_pe_cancel(|| {
        with_app(App::close_editor);
    });
    window.on_edit_hotkey(|index| {
        with_app(|app| app.open_hotkey_editor(Some(index as usize)));
    });
    window.on_new_hotkey(|| {
        with_app(|app| app.open_hotkey_editor(None));
    });
    window.on_he_start_capture(|| {
        with_app(App::start_capture);
    });
    window.on_he_cycle_toggled(|index, on| {
        with_app(|app| app.on_cycle_toggled(index as usize, on));
    });
    window.on_he_save(|| {
        with_app(App::save_hotkey);
    });
    window.on_he_delete(|| {
        with_app(App::delete_hotkey);
    });
    window.on_he_cancel(|| {
        with_app(App::close_editor);
    });
    {
        use slint::winit_030::{EventResult, WinitWindowAccessor};
        window.window().on_winit_window_event(|_, event| {
            try_with_app(|app| app.on_window_event(event)).unwrap_or(EventResult::Propagate)
        });
    }
    window.on_quit_requested(quit);
    window.window().on_close_requested(|| {
        let mut hide = true;
        with_app(|app| {
            // Leaving an editor puts the screen and the hotkeys back.
            app.close_editor();
            hide = app.settings.hide_on_close && app.tray.is_some();
        });
        if hide {
            slint::CloseRequestResponse::HideWindow
        } else {
            quit();
            slint::CloseRequestResponse::HideWindow
        }
    });
}

fn on_tray_action(action: TrayAction, service: &ServiceHandle) {
    match action {
        TrayAction::Apply(id) => {
            service.send(Command::Apply(id));
            with_app(|app| {
                if let Some(tray) = &mut app.tray {
                    tray.invalidate();
                }
            });
        }
        TrayAction::Setup => {
            service.send(Command::BeginSetup);
            with_app(App::show);
        }
        TrayAction::Show => with_app(App::show),
        TrayAction::Quit => quit(),
    }
}

/// Restores the default (if enabled), then leaves the event loop.
fn quit() {
    with_app(|app| {
        let _ = app.window.hide();
        app.service.shutdown(SHUTDOWN_TIMEOUT);
    });
    let _ = slint::quit_event_loop();
}

impl App {
    fn show(&mut self) {
        if let Err(err) = self.window.show() {
            tracing::warn!("cannot show the window: {err}");
        }
        use slint::winit_030::WinitWindowAccessor;
        self.window.window().with_winit_window(|w| {
            w.set_minimized(false);
            w.focus_window();
        });
    }

    fn send_settings(&mut self) {
        let w = &self.window;
        let mut settings = self.settings.clone();
        settings.start_with_windows = w.get_start_with_windows();
        settings.start_hidden = w.get_start_hidden();
        settings.hide_on_close = w.get_hide_on_close();
        settings.restore_default_on_exit = w.get_restore_on_exit();
        settings.guard.enabled = w.get_guard_enabled();
        self.settings = settings.clone();
        self.service.send(Command::UpdateSettings(settings));
    }

    fn update(&mut self, status: &Status) {
        self.status = status.clone();
        let w = &self.window;
        self.settings = status.settings.clone();
        w.set_active_name(status.active_name.clone().into());
        w.set_message(status.message.clone().unwrap_or_default().into());
        w.set_fatal(status.fatal.clone().unwrap_or_default().into());
        w.set_has_default(status.has_default);
        w.set_setup_open(status.setup.is_some());
        if let Some(setup) = &status.setup {
            w.set_setup_displays(model(setup.iter().map(snapshot_row).collect()));
        }
        w.set_displays(model(status.displays.iter().map(display_row).collect()));

        let mut profiles = vec![ProfileRow {
            id: DEFAULT_PROFILE.into(),
            name: "Default".into(),
            summary: if status.has_default {
                "Your validated display settings".into()
            } else {
                "Not set up yet".into()
            },
            active: status.active.as_deref() == Some(DEFAULT_PROFILE),
        }];
        profiles.extend(status.profiles.iter().map(|p| ProfileRow {
            id: p.id.clone().into(),
            name: p.name.clone().into(),
            summary: p.summary.clone().into(),
            active: status.active.as_deref() == Some(p.id.as_str()),
        }));
        w.set_profiles(model(profiles));
        w.set_hotkeys(model(
            status
                .hotkeys
                .iter()
                .map(|h| HotkeyRow {
                    keys: h.keys.clone().into(),
                    action: h.action.clone().into(),
                    state: match (&h.error, h.pending) {
                        (Some(e), _) => format!("Unavailable: {e}"),
                        (None, true) => "Registering…".into(),
                        (None, false) => "Ready".into(),
                    }
                    .into(),
                    ok: h.error.is_none(),
                })
                .collect(),
        ));
        w.set_problems(status.problems.join("\n").into());

        let s = &status.settings;
        w.set_start_with_windows(s.start_with_windows);
        w.set_start_hidden(s.start_hidden);
        w.set_hide_on_close(s.hide_on_close);
        w.set_restore_on_exit(s.restore_default_on_exit);
        w.set_guard_enabled(s.guard.enabled);

        if let Some(tray) = &mut self.tray {
            tray.update(status);
        }

        if std::mem::take(&mut self.first_status) {
            let hidden = self.background || s.start_hidden;
            if !hidden || status.needs_setup || status.fatal.is_some() || self.tray.is_none() {
                self.show();
            }
        }
    }
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

fn display_row(info: &DisplayInfo) -> DisplayRow {
    DisplayRow {
        name: format!(
            "{}{}",
            info.name,
            if info.primary { "  ·  primary" } else { "" }
        )
        .into(),
        details: format!("{}  ·  {}  ·  {}", info.id, info.gdi_name, info.adapter).into(),
        vibrance: match info.vibrance {
            Some(r) => format!("Range {}–{}, driver default {}", r.min, r.max, r.default),
            None => "Not available".into(),
        }
        .into(),
        curve: if info.gamma_ramp {
            "Adjustable"
        } else {
            "Not available"
        }
        .into(),
        mode: color_mode(info.color_mode).into(),
        notes: info.notes.join("\n").into(),
    }
}

fn snapshot_row(s: &DisplaySnapshot) -> DisplayRow {
    let mut row = display_row(&s.info);
    row.vibrance = match (s.vibrance, s.info.vibrance) {
        (Some(level), Some(r)) if level == r.default => {
            format!("{level} (the driver default)")
        }
        (Some(level), Some(r)) => format!("{level} (driver default is {})", r.default),
        (Some(level), None) => level.to_string(),
        (None, _) => "Not available — left untouched".into(),
    }
    .into();
    row.curve = match &s.ramp {
        Some(ramp) if ramp.distance_from_identity() <= RAMP_TOLERANCE => {
            "Unmodified (linear)".into()
        }
        Some(_) => "Customized (by a calibration tool, the NVIDIA panel or another app) — kept exactly as is".into(),
        None => "Not available — left untouched".into(),
    };
    row
}

fn color_mode(mode: ColorMode) -> &'static str {
    match mode {
        ColorMode::Sdr => "SDR",
        ColorMode::WideColor => "SDR with Auto Color Management",
        ColorMode::Hdr => "HDR — color curves have no effect while HDR is on",
        ColorMode::Unknown => "Unknown",
    }
}
