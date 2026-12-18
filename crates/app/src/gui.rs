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
use npt_core::{Hotkey, Settings};
use npt_display::windows::WindowsBackend;
use npt_engine::service::{self, Command, DefaultChoice, Files, Hooks, ServiceHandle, Status};
use npt_platform::paths::AppPaths;
use npt_platform::windows::{autostart, shell};
use npt_platform::{SingleInstance, SystemEvent, SystemEvents};
use slint::ComponentHandle;

use crate::scene::Gallery;
use crate::tray::{Tray, TrayAction};
use crate::{Actions, AppData, HotkeyForm, MainWindow, Page, ProfileForm, VERSION, view};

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
    /// The sample scene through each profile, created when the window is first shown.
    gallery: Option<Gallery>,
    /// GDI name of the display the pictures were made for.
    shown_on: Option<String>,
    /// The status message was dismissed, or left behind by going to another page.
    message_seen: bool,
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
    window.global::<AppData>().set_version(VERSION.into());
    connect_callbacks(&window, &service);
    style_title_bar(&window);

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
            gallery: None,
            shown_on: None,
            message_seen: false,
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
    let actions = window.global::<Actions>();
    let s = service.clone();
    actions.on_apply(move |id| {
        // The same problem again must show again.
        with_app(|app| app.message_seen = false);
        s.send(Command::Apply(id.into()));
    });
    let s = service.clone();
    actions.on_begin_setup(move || s.send(Command::BeginSetup));
    let s = service.clone();
    actions.on_use_current(move || s.send(Command::ValidateDefault(DefaultChoice::Current)));
    let s = service.clone();
    actions.on_use_driver_defaults(move || {
        s.send(Command::ValidateDefault(DefaultChoice::DriverDefaults));
    });
    let s = service.clone();
    actions.on_cancel_setup(move || s.send(Command::CancelSetup));
    actions.on_dismiss_message(|| with_app(App::dismiss_message));
    actions.on_settings_changed(|| with_app(App::send_settings));
    actions.on_edit_config(|| {
        with_app(|app| {
            if let Err(err) = shell::edit_text_file(&app.paths.config) {
                app.set_message(&format!("Cannot open the config file: {err:#}"));
            }
        });
    });
    actions.on_open_data_folder(|| {
        with_app(|app| {
            let folder = app
                .paths
                .config
                .parent()
                .map(PathBuf::from)
                .unwrap_or_default();
            if let Err(err) = shell::open_folder(&folder) {
                app.set_message(&format!("Cannot open the folder: {err:#}"));
            }
        });
    });
    actions.on_show_report(|| with_app(|app| app.show_report()));
    actions.on_go(|page| with_app(|app| app.go(page)));
    actions.on_edit_profile(|id| with_app(|app| app.open_profile_editor(Some(id.into()))));
    actions.on_new_profile(|| with_app(|app| app.open_profile_editor(None)));
    actions.on_edit_hotkey(|index| with_app(|app| app.open_hotkey_editor(Some(index as usize))));
    actions.on_new_hotkey(|| with_app(|app| app.open_hotkey_editor(None)));
    actions.on_quit(quit);

    let form = window.global::<ProfileForm>();
    form.on_changed(|| with_app(App::on_profile_changed));
    form.on_display_toggled(|index, on| {
        with_app(|app| app.on_profile_display_toggled(index as usize, on));
    });
    form.on_neutral(|| with_app(App::neutral_profile));
    form.on_save(|| with_app(App::save_profile));
    form.on_delete(|| with_app(App::delete_profile));
    form.on_cancel(|| with_app(App::close_editor));

    let form = window.global::<HotkeyForm>();
    form.on_start_capture(|| with_app(App::start_capture));
    form.on_action_picked(|index| with_app(|app| app.on_action_picked(index)));
    form.on_profile_picked(|index| with_app(|app| app.on_profile_picked(index as usize)));
    form.on_save(|| with_app(App::save_hotkey));
    form.on_delete(|| with_app(App::delete_hotkey));
    form.on_cancel(|| with_app(App::close_editor));
    {
        use slint::winit_030::{EventResult, WinitWindowAccessor};
        window.window().on_winit_window_event(|_, event| {
            try_with_app(|app| app.on_window_event(event)).unwrap_or(EventResult::Propagate)
        });
    }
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

/// Matches the native title bar to the window (Windows 11; Windows 10 only gets it dark).
fn style_title_bar(window: &MainWindow) {
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::platform::windows::{Color, WindowExtWindows};
    let weak = window.as_weak();
    let result = slint::spawn_local(async move {
        let Some(window) = weak.upgrade() else {
            return;
        };
        match window.window().winit_window().await {
            Ok(w) => {
                let chrome = Color::from_rgb(0x1b, 0x1b, 0x1b);
                w.set_title_background_color(Some(chrome));
                w.set_title_text_color(Color::from_rgb(0xc4, 0xc4, 0xc4));
                w.set_border_color(Some(Color::from_rgb(0x38, 0x38, 0x38)));
            }
            Err(err) => tracing::debug!("title bar not styled: {err}"),
        }
    });
    if let Err(err) = result {
        tracing::debug!("title bar not styled: {err}");
    }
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
        self.refresh();
        if let Err(err) = self.window.show() {
            tracing::warn!("cannot show the window: {err}");
        }
        use slint::winit_030::WinitWindowAccessor;
        self.window.window().with_winit_window(|w| {
            w.set_minimized(false);
            w.focus_window();
        });
    }

    fn set_message(&self, text: &str) {
        self.window.global::<AppData>().set_message(text.into());
    }

    fn dismiss_message(&mut self) {
        self.message_seen = true;
        self.set_message("");
    }

    fn go(&mut self, page: Page) {
        self.close_editor();
        self.dismiss_message();
        self.window.global::<AppData>().set_page(page);
    }

    /// Opens the read-only compatibility report in a text editor.
    fn show_report(&self) {
        let path = self.paths.logs.join("report.txt");
        // Queries every display: too slow for the UI thread.
        let spawned = std::thread::Builder::new()
            .name("report".into())
            .spawn(move || {
                let report = crate::diagnose::run(false);
                let opened = std::fs::create_dir_all(path.parent().unwrap_or(&path))
                    .and_then(|()| std::fs::write(&path, report))
                    .map_err(anyhow::Error::from)
                    .and_then(|()| shell::edit_text_file(&path));
                if let Err(err) = opened {
                    let text = format!("Cannot open the report: {err:#}");
                    let _ = slint::invoke_from_event_loop(move || {
                        with_app(|app| app.set_message(&text));
                    });
                }
            });
        if let Err(err) = spawned {
            self.set_message(&format!("Cannot create the report: {err}"));
        }
    }

    fn send_settings(&mut self) {
        let w = self.window.global::<AppData>();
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
        if status.message != self.status.message {
            self.message_seen = false;
        }
        self.status = status.clone();
        self.settings = status.settings.clone();
        // Switching profiles from a game must not cost anything for a hidden window.
        if self.window.window().is_visible() {
            self.refresh();
        }

        if let Some(tray) = &mut self.tray {
            tray.update(status);
        }

        if std::mem::take(&mut self.first_status) {
            let hidden = self.background || status.settings.start_hidden;
            if !hidden || status.needs_setup || status.fatal.is_some() || self.tray.is_none() {
                self.show();
            }
        }
    }

    /// Shows the latest status in the window.
    fn refresh(&mut self) {
        self.shown_on = self.window_display();
        let gallery = self.gallery.get_or_insert_with(Gallery::new);
        view::show(
            &self.window,
            &self.status,
            gallery,
            self.shown_on.as_deref(),
        );
        if self.message_seen {
            self.set_message("");
        }
        self.refresh_hotkey_editor();
    }

    /// The pictures depend on the display they are shown on.
    fn on_window_moved(&mut self) {
        if self.gallery.is_some() && self.window_display() != self.shown_on {
            self.refresh();
        }
    }
}
