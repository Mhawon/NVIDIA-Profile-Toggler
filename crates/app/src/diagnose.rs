//! `--diagnose` and `--reset`.
//!
//! The report is plain Markdown so users can paste it straight into an issue.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use npt_core::{ColorSettings, GammaRamp};
use npt_display::apply::{self, Outcome, RAMP_TOLERANCE};
use npt_display::windows::{WindowsBackend, os_description};
use npt_display::{ColorBackend, ColorMode, DisplayInfo};

/// Curves tried by `--write-test`, from mild to extreme.
const CURVE_TESTS: &[(&str, ColorSettings)] = &[
    ("mild (brightness 0.55)", settings(0.55, 0.5, 1.0)),
    ("gamma 1.5", settings(0.5, 0.5, 1.5)),
    ("gamma 2.0", settings(0.5, 0.5, 2.0)),
    ("gamma 2.8 (max)", settings(0.5, 0.5, 2.8)),
    ("gamma 0.5", settings(0.5, 0.5, 0.5)),
    ("contrast 0.8", settings(0.5, 0.8, 1.0)),
    ("legacy 'Tarkov' profile", settings(0.55, 0.7, 2.8)),
];

const fn settings(brightness: f32, contrast: f32, gamma: f32) -> ColorSettings {
    ColorSettings {
        vibrance: 50,
        brightness,
        contrast,
        gamma,
    }
}

pub fn run(write_test: bool) -> String {
    let mut out = String::new();
    let mut backend = WindowsBackend::new();

    let _ = writeln!(out, "## NVIDIA Profile Toggler diagnostic\n");
    let _ = writeln!(out, "- App: {}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(out, "- OS: {}", os_description());
    match backend.nvapi() {
        Ok(nv) => {
            let _ = writeln!(
                out,
                "- NVIDIA driver: {} — {}",
                nv.driver_version()
                    .unwrap_or_else(|| "unknown version".into()),
                nv.interface_version().unwrap_or_default()
            );
        }
        Err(e) => {
            let _ = writeln!(out, "- NVIDIA driver: not available ({e})");
        }
    }

    let displays = match backend.displays() {
        Ok(d) => d,
        Err(e) => {
            let _ = writeln!(out, "\n**Could not enumerate displays:** {e}");
            return out;
        }
    };
    let _ = writeln!(out, "- Active displays: {}\n", displays.len());

    for (index, display) in displays.iter().enumerate() {
        describe(&mut out, index + 1, display, &mut backend);
        if write_test {
            write_tests(&mut out, display, &mut backend);
        }
    }
    if !write_test {
        let _ = writeln!(
            out,
            "_Read-only report. Run with `--diagnose --write-test` to test writing._"
        );
    }
    out
}

fn describe(out: &mut String, n: usize, d: &DisplayInfo, backend: &mut WindowsBackend) {
    let _ = writeln!(
        out,
        "### Display {n}: {}{}\n",
        d.name,
        if d.primary { " (primary)" } else { "" }
    );
    let _ = writeln!(out, "- ID: `{}`", d.id);
    let _ = writeln!(out, "- GDI name: `{}`", d.gdi_name);
    let gpu = backend.nvapi().ok().and_then(|nv| {
        nv.display_handle(&d.gdi_name)
            .ok()
            .and_then(|h| nv.gpu_name(h))
    });
    let _ = writeln!(out, "- GPU: {}", gpu.unwrap_or_else(|| d.adapter.clone()));
    let _ = writeln!(
        out,
        "- Color mode: {}",
        match d.color_mode {
            ColorMode::Sdr => "SDR",
            ColorMode::WideColor => "SDR with Auto Color Management",
            ColorMode::Hdr => "HDR",
            ColorMode::Unknown => "unknown",
        }
    );
    match d.vibrance {
        Some(range) => {
            let current = backend
                .read_vibrance(&d.id)
                .map_or_else(|e| format!("unreadable ({e})"), |v| v.to_string());
            let _ = writeln!(
                out,
                "- Digital vibrance: {current} (range {}..={}, default {})",
                range.min, range.max, range.default
            );
        }
        None => {
            let _ = writeln!(out, "- Digital vibrance: not available");
        }
    }
    match backend.read_ramp(&d.id) {
        Ok(ramp) => {
            let _ = writeln!(
                out,
                "- Gamma ramp: readable, {} (max distance from linear: {})",
                if ramp.distance_from_identity() <= RAMP_TOLERANCE {
                    "linear"
                } else {
                    "already adjusted"
                },
                ramp.distance_from_identity()
            );
        }
        Err(e) => {
            let _ = writeln!(out, "- Gamma ramp: not readable ({e})");
        }
    }
    for note in &d.notes {
        let _ = writeln!(out, "- Note: {note}");
    }
    let _ = writeln!(out);
}

fn write_tests(out: &mut String, d: &DisplayInfo, backend: &mut WindowsBackend) {
    let _ = writeln!(out, "#### Write test\n");

    if let Some(range) = d.vibrance {
        match backend.read_vibrance(&d.id) {
            Ok(original) => {
                let test_level = if original + 10 <= range.max {
                    original + 10
                } else {
                    original - 10
                };
                let mut settings = ColorSettings::NEUTRAL;
                settings.vibrance = u8::try_from(test_level.clamp(0, 100)).unwrap_or(50);
                let start = Instant::now();
                let outcome = apply::apply_vibrance(backend, d, &settings);
                let elapsed = start.elapsed();
                let restored = backend.write_vibrance(&d.id, original).is_ok()
                    && backend.read_vibrance(&d.id).ok() == Some(original);
                let _ = writeln!(
                    out,
                    "- Vibrance {original} → {test_level}: {} in {}, restored: {}",
                    outcome_text(&outcome),
                    ms(elapsed),
                    yes_no(restored)
                );
            }
            Err(e) => {
                let _ = writeln!(out, "- Vibrance: could not read current level ({e})");
            }
        }
    }

    if d.color_mode == ColorMode::Hdr || !d.gamma_ramp {
        let _ = writeln!(
            out,
            "- Gamma curves: skipped (not supported on this display)\n"
        );
        return;
    }
    let original = match backend.read_ramp(&d.id) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(out, "- Gamma curves: could not read current ramp ({e})\n");
            return;
        }
    };
    for (label, settings) in CURVE_TESTS {
        let target = GammaRamp::from_settings(settings);
        let start = Instant::now();
        let outcome = apply::apply_ramp(backend, d, &target);
        let _ = writeln!(
            out,
            "- Curve {label} (distance {}): {} in {}",
            target.distance_from_identity(),
            outcome_text(&outcome),
            ms(start.elapsed())
        );
    }
    let restored = backend.write_ramp(&d.id, &original).is_ok()
        && backend
            .read_ramp(&d.id)
            .is_ok_and(|r| r.max_deviation(&original) <= RAMP_TOLERANCE);
    let _ = writeln!(
        out,
        "- Original gamma ramp restored: {}\n",
        yes_no(restored)
    );
}

/// `--reset`: linear gamma and driver-default vibrance everywhere.
pub fn reset() -> String {
    let mut out = String::new();
    let mut backend = WindowsBackend::new();
    let displays = match backend.displays() {
        Ok(d) => d,
        Err(e) => return format!("Could not enumerate displays: {e}\n"),
    };
    for d in &displays {
        let mut neutral = ColorSettings::NEUTRAL;
        if let Some(range) = d.vibrance {
            neutral.vibrance = u8::try_from(range.default.clamp(0, 100)).unwrap_or(50);
        }
        let report = apply::apply(&mut backend, d, &neutral);
        let _ = writeln!(
            out,
            "{} ({}): vibrance {}, gamma {}",
            d.name,
            d.id,
            outcome_text(&report.vibrance),
            outcome_text(&report.curve)
        );
    }
    out
}

fn outcome_text(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Applied => "OK".into(),
        Outcome::Unchanged => "OK (unchanged)".into(),
        Outcome::Rejected(why) => format!("**REJECTED** — {why}"),
        Outcome::Unsupported(why) => format!("unsupported — {why}"),
        Outcome::Failed(why) => format!("**FAILED** — {why}"),
    }
}

fn ms(d: Duration) -> String {
    format!("{:.1} ms", d.as_secs_f64() * 1000.0)
}

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "**NO**" }
}
