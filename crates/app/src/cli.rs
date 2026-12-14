//! Command-line actions. The app itself is driven by hotkeys and the tray; these
//! exist for troubleshooting only.

pub enum Command {
    /// Start the app. `background`: no window unless the setup is needed.
    Gui {
        background: bool,
    },
    Version,
    Help,
    Diagnose {
        write_test: bool,
        output: Option<String>,
    },
    Reset,
}

pub const HELP: &str = "\
NVIDIA Profile Toggler

USAGE:
    nvidia-profile-toggler [OPTIONS]

With no option, starts the app (tray icon and window).

OPTIONS:
    --background          Start in the system tray without showing the window
    --diagnose            Print a compatibility report (read-only)
        --write-test      Also test writing vibrance and gamma curves on every display,
                          then restore them. Screens flicker briefly.
        --output <FILE>   Also save the report to FILE
    --reset               Restore neutral colors on every display (linear gamma,
                          driver default vibrance)
    -V, --version         Print the version
    -h, --help            Print this help
";

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let args: Vec<String> = args.into_iter().collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let value_of = |flag: &str| -> Result<Option<String>, String> {
        match args.iter().position(|a| a == flag) {
            None => Ok(None),
            Some(i) => args
                .get(i + 1)
                .filter(|v| !v.starts_with("--"))
                .cloned()
                .map(Some)
                .ok_or_else(|| format!("{flag} needs a value")),
        }
    };

    let known = [
        "--background",
        "--diagnose",
        "--write-test",
        "--output",
        "--reset",
        "--version",
        "-V",
        "--help",
        "-h",
    ];
    let output = value_of("--output")?;
    if let Some(unknown) = args
        .iter()
        .filter(|a| Some(*a) != output.as_ref())
        .find(|a| !known.contains(&a.as_str()))
    {
        return Err(format!("unknown argument: {unknown}"));
    }

    Ok(if has("--help") || has("-h") {
        Command::Help
    } else if has("--version") || has("-V") {
        Command::Version
    } else if has("--diagnose") {
        Command::Diagnose {
            write_test: has("--write-test"),
            output,
        }
    } else if has("--reset") {
        Command::Reset
    } else if has("--write-test") || output.is_some() {
        return Err("--write-test and --output go with --diagnose".into());
    } else {
        Command::Gui {
            background: has("--background"),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Command, String> {
        parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parses_commands() {
        assert!(matches!(p(&[]), Ok(Command::Gui { background: false })));
        assert!(matches!(
            p(&["--background"]),
            Ok(Command::Gui { background: true })
        ));
        assert!(matches!(p(&["--reset"]), Ok(Command::Reset)));
        assert!(matches!(
            p(&["--diagnose", "--write-test", "--output", "r.txt"]),
            Ok(Command::Diagnose { write_test: true, output: Some(o) }) if o == "r.txt"
        ));
    }

    #[test]
    fn rejects_bad_input() {
        assert!(p(&["--bogus"]).is_err());
        assert!(p(&["--diagnose", "--output"]).is_err());
        assert!(p(&["--write-test"]).is_err());
    }
}
