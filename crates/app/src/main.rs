// No console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod cli;
#[cfg(windows)]
mod diagnose;
#[cfg(windows)]
mod gui;
#[cfg(windows)]
mod logging;
#[cfg(windows)]
mod scene;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod view;

slint::include_modules!();

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> anyhow::Result<()> {
    let command = cli::parse(std::env::args().skip(1));
    if !matches!(command, Ok(cli::Command::Gui { .. })) {
        #[cfg(windows)]
        npt_platform::attach_parent_console();
    }
    match command {
        #[cfg(windows)]
        Ok(cli::Command::Gui { background }) => gui::run(background),
        Ok(cli::Command::Version) => {
            println!("nvidia-profile-toggler {VERSION}");
            Ok(())
        }
        Ok(cli::Command::Help) => {
            print!("{}", cli::HELP);
            Ok(())
        }
        #[cfg(windows)]
        Ok(cli::Command::Diagnose { write_test, output }) => {
            if write_test {
                eprintln!("Testing writes: your screens will flicker briefly…");
            }
            let report = diagnose::run(write_test);
            print!("{report}");
            if let Some(path) = output {
                std::fs::write(&path, &report)?;
                eprintln!("Report saved to {path}");
            }
            Ok(())
        }
        #[cfg(windows)]
        Ok(cli::Command::Reset) => {
            print!("{}", diagnose::reset());
            Ok(())
        }
        #[cfg(not(windows))]
        Ok(_) => anyhow::bail!("this command is only available on Windows"),
        Err(message) => {
            eprintln!("error: {message}\n\n{}", cli::HELP);
            std::process::exit(2);
        }
    }
}
