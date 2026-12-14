//! Applying color settings with read-back verification.
//!
//! Only what differs from the current state is written: no reset step, so no flash.

use std::time::{Duration, Instant};

use npt_core::{ColorSettings, GammaRamp};

use crate::{BackendError, ColorBackend, DisplayInfo};

/// Read-back values may differ slightly from what was written (drivers can quantize
/// the ramp to their LUT precision). Anything above this is treated as a rejection.
pub const RAMP_TOLERANCE: u16 = 256;

/// What happened to one adjustment on one display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Written and verified.
    Applied,
    /// Already at the requested value: nothing written.
    Unchanged,
    /// The OS or driver refused it, or the read-back does not match.
    Rejected(String),
    /// The display cannot do this (reason given).
    Unsupported(String),
    /// Unexpected error.
    Failed(String),
}

impl Outcome {
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Applied | Self::Unchanged)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyReport {
    pub vibrance: Outcome,
    pub curve: Outcome,
    pub elapsed: Duration,
}

impl ApplyReport {
    pub fn is_ok(&self) -> bool {
        self.vibrance.is_ok() && self.curve.is_ok()
    }
}

/// Applies `settings` to `display` and verifies the result.
pub fn apply<B: ColorBackend + ?Sized>(
    backend: &mut B,
    display: &DisplayInfo,
    settings: &ColorSettings,
) -> ApplyReport {
    let start = Instant::now();
    let vibrance = apply_vibrance(backend, display, settings);
    let curve = apply_ramp(backend, display, &GammaRamp::from_settings(settings));
    ApplyReport {
        vibrance,
        curve,
        elapsed: start.elapsed(),
    }
}

/// Applies the vibrance of `settings`.
pub fn apply_vibrance<B: ColorBackend + ?Sized>(
    backend: &mut B,
    display: &DisplayInfo,
    settings: &ColorSettings,
) -> Outcome {
    apply_vibrance_level(backend, display, i32::from(settings.vibrance))
}

/// Writes the raw vibrance `level` (clamped to the driver range) if needed and verifies it.
pub fn apply_vibrance_level<B: ColorBackend + ?Sized>(
    backend: &mut B,
    display: &DisplayInfo,
    level: i32,
) -> Outcome {
    let Some(range) = display.vibrance else {
        return Outcome::Unsupported("digital vibrance is not available on this display".into());
    };
    let target = range.clamp(level);
    let id = &display.id;
    let result = (|| -> Result<Outcome, BackendError> {
        if backend.read_vibrance(id)? == target {
            return Ok(Outcome::Unchanged);
        }
        backend.write_vibrance(id, target)?;
        let now = backend.read_vibrance(id)?;
        Ok(if now == target {
            Outcome::Applied
        } else {
            Outcome::Rejected(format!("driver reports level {now} instead of {target}"))
        })
    })();
    result.unwrap_or_else(into_outcome)
}

/// Writes `target` if needed and verifies it by reading the ramp back.
pub fn apply_ramp<B: ColorBackend + ?Sized>(
    backend: &mut B,
    display: &DisplayInfo,
    target: &GammaRamp,
) -> Outcome {
    if display.color_mode == crate::ColorMode::Hdr {
        return Outcome::Unsupported("HDR is on: Windows ignores gamma ramps in HDR".into());
    }
    if !display.gamma_ramp {
        return Outcome::Unsupported("this display has no adjustable gamma ramp".into());
    }
    let id = &display.id;
    let result = (|| -> Result<Outcome, BackendError> {
        if backend.read_ramp(id)?.max_deviation(target) <= RAMP_TOLERANCE {
            return Ok(Outcome::Unchanged);
        }
        backend.write_ramp(id, target)?;
        let deviation = backend.read_ramp(id)?.max_deviation(target);
        Ok(if deviation <= RAMP_TOLERANCE {
            Outcome::Applied
        } else {
            Outcome::Rejected(format!(
                "Windows kept a different curve (read-back differs by {deviation}/65535)"
            ))
        })
    })();
    result.unwrap_or_else(into_outcome)
}

fn into_outcome(err: BackendError) -> Outcome {
    match err {
        BackendError::Rejected(reason) => Outcome::Rejected(reason),
        BackendError::Unsupported(reason) => Outcome::Unsupported(reason),
        other => Outcome::Failed(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockBackend;
    use crate::{ColorMode, DisplayId};

    const TARKOV: ColorSettings = ColorSettings {
        vibrance: 90,
        brightness: 0.55,
        contrast: 0.7,
        gamma: 2.8,
    };

    fn first(backend: &mut MockBackend) -> DisplayInfo {
        backend.displays().unwrap().remove(0)
    }

    #[test]
    fn applies_then_reports_unchanged() {
        let mut backend = MockBackend::default().with_nvidia_display("a");
        let display = first(&mut backend);

        let report = apply(&mut backend, &display, &TARKOV);
        assert_eq!(report.vibrance, Outcome::Applied);
        assert_eq!(report.curve, Outcome::Applied);

        let again = apply(&mut backend, &display, &TARKOV);
        assert_eq!(again.vibrance, Outcome::Unchanged);
        assert_eq!(again.curve, Outcome::Unchanged);
        assert_eq!(backend.writes(), 2, "second apply must not write anything");
    }

    #[test]
    fn strong_curve_rejected_by_os_is_reported() {
        let mut backend = MockBackend::default()
            .with_nvidia_display("a")
            .rejecting_ramps_beyond(10_000);
        let display = first(&mut backend);

        let report = apply(&mut backend, &display, &TARKOV);
        assert!(matches!(report.curve, Outcome::Rejected(_)), "{report:?}");
        assert_eq!(report.vibrance, Outcome::Applied);
    }

    #[test]
    fn silently_ignored_curve_is_caught_by_read_back() {
        let mut backend = MockBackend::default()
            .with_nvidia_display("a")
            .silently_ignoring_ramps();
        let display = first(&mut backend);

        assert!(matches!(
            apply(&mut backend, &display, &TARKOV).curve,
            Outcome::Rejected(_)
        ));
    }

    #[test]
    fn non_nvidia_display_gets_curve_only() {
        let mut backend = MockBackend::default().with_other_display("igpu");
        let display = first(&mut backend);

        let report = apply(&mut backend, &display, &TARKOV);
        assert!(matches!(report.vibrance, Outcome::Unsupported(_)));
        assert_eq!(report.curve, Outcome::Applied);
    }

    #[test]
    fn hdr_display_skips_curve() {
        let mut backend = MockBackend::default().with_nvidia_display("hdr");
        let mut display = first(&mut backend);
        display.color_mode = ColorMode::Hdr;

        let report = apply(&mut backend, &display, &TARKOV);
        assert!(matches!(report.curve, Outcome::Unsupported(_)));
        assert_eq!(report.vibrance, Outcome::Applied);
    }

    #[test]
    fn vibrance_is_clamped_to_driver_range() {
        let mut backend = MockBackend::default().with_nvidia_display("a");
        let mut display = first(&mut backend);
        display.vibrance = Some(crate::VibranceRange {
            min: 0,
            max: 63,
            default: 0,
        });

        apply(&mut backend, &display, &TARKOV);
        assert_eq!(backend.read_vibrance(&DisplayId("a".into())).unwrap(), 63);
    }
}
