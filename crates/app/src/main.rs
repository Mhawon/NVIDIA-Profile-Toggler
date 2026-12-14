// No console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod tray;

slint::include_modules!();

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> anyhow::Result<()> {
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("nvidia-profile-toggler {VERSION}");
        return Ok(());
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    #[cfg(windows)]
    let _instance = match npt_platform::SingleInstance::acquire()? {
        Some(guard) => guard,
        None => {
            tracing::info!("another instance is already running, exiting");
            return Ok(());
        }
    };

    let window = MainWindow::new()?;
    window.set_version(VERSION.into());
    window.on_quit_requested(|| {
        let _ = slint::quit_event_loop();
    });

    // The tray can be unavailable (e.g. Explorer not ready yet at logon): keep the
    // app usable through its window instead of exiting.
    #[cfg(windows)]
    let _tray = match tray::Tray::new(window.as_weak()) {
        Ok(tray) => Some(tray),
        Err(err) => {
            tracing::warn!("tray icon unavailable, continuing without it: {err:#}");
            None
        }
    };

    window.show()?;
    // Keep running when the window is closed: the tray owns the app's lifetime.
    slint::run_event_loop_until_quit()?;
    Ok(())
}
