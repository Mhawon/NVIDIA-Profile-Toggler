//! Display enumeration and color backends.
//!
//! Real backends (NVAPI digital vibrance, GDI gamma ramp, experimental NVAPI CSC)
//! land in phase 1. This crate already defines the backend contract and a mock
//! implementation so the engine can be developed and tested on any platform.

pub mod mock;

use npt_core::ColorSettings;

/// Stable identifier of a physical display (derived from EDID on Windows).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DisplayId(pub String);

/// What a backend can do on a given display.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub vibrance: bool,
    pub gamma_curve: bool,
}

/// Outcome of applying settings to one display.
#[derive(Debug, Clone, PartialEq)]
pub enum ApplyOutcome {
    /// Written and verified by reading it back.
    Applied,
    /// The OS or driver accepted the call but the read-back differs.
    Rejected { reason: String },
    /// This display does not support the requested adjustment.
    Unsupported,
}

#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    #[error("unknown display {0:?}")]
    UnknownDisplay(DisplayId),
    #[error("backend failure: {0}")]
    Failure(String),
}

/// A way to read and write color settings on displays.
pub trait ColorBackend {
    fn displays(&self) -> Result<Vec<DisplayId>, BackendError>;
    fn capabilities(&self, display: &DisplayId) -> Result<Capabilities, BackendError>;
    fn read(&self, display: &DisplayId) -> Result<ColorSettings, BackendError>;
    fn apply(
        &mut self,
        display: &DisplayId,
        settings: &ColorSettings,
    ) -> Result<ApplyOutcome, BackendError>;
}
