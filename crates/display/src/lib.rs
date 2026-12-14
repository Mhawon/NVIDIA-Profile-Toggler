//! Display enumeration and color backends.
//!
//! A [`ColorBackend`] exposes low-level reads and writes (vibrance level, gamma ramp).
//! [`apply::apply`] builds on it to apply a profile with read-back verification, the
//! same way for every backend, so the logic is tested once against [`mock::MockBackend`].

pub mod apply;
pub mod edid;
pub mod identity;
pub mod mock;
#[cfg(windows)]
pub mod windows;

use npt_core::GammaRamp;

/// Stable identifier of a physical monitor, derived from its EDID (see [`identity`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DisplayId(pub String);

impl std::fmt::Display for DisplayId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// How Windows currently drives the display's colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    /// Classic SDR pipeline: gamma ramps apply.
    Sdr,
    /// Windows 11 Auto Color Management / wide color gamut on an SDR display.
    WideColor,
    /// HDR is on: gamma ramps have no effect.
    Hdr,
    /// Could not be determined (older Windows or query failure).
    Unknown,
}

/// Digital vibrance range reported by the NVIDIA driver for one display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VibranceRange {
    pub min: i32,
    pub max: i32,
    pub default: i32,
}

impl VibranceRange {
    pub fn clamp(&self, level: i32) -> i32 {
        level.clamp(self.min, self.max)
    }
}

/// Everything known about one active display.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayInfo {
    pub id: DisplayId,
    /// Monitor name, e.g. "DELL S2721DGF".
    pub name: String,
    /// GDI device name such as `\\.\DISPLAY1`. Changes across reconnects: never persist it.
    pub gdi_name: String,
    /// Name of the GPU driving the display.
    pub adapter: String,
    pub primary: bool,
    pub color_mode: ColorMode,
    /// `None` when digital vibrance is not available (non-NVIDIA GPU, driver refusal…).
    pub vibrance: Option<VibranceRange>,
    /// Whether this display has a readable gamma ramp.
    pub gamma_ramp: bool,
    /// Human-readable explanations for missing capabilities.
    pub notes: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    #[error("unknown display {0}")]
    UnknownDisplay(DisplayId),
    #[error("not supported on this display: {0}")]
    Unsupported(String),
    /// The call itself was refused (e.g. `SetDeviceGammaRamp` returned FALSE).
    #[error("rejected: {0}")]
    Rejected(String),
    #[error("{0}")]
    Failure(String),
}

/// Low-level access to the color controls of the active displays.
pub trait ColorBackend {
    /// Re-enumerates the active displays and their capabilities.
    fn displays(&mut self) -> Result<Vec<DisplayInfo>, BackendError>;
    fn read_vibrance(&mut self, display: &DisplayId) -> Result<i32, BackendError>;
    fn write_vibrance(&mut self, display: &DisplayId, level: i32) -> Result<(), BackendError>;
    fn read_ramp(&mut self, display: &DisplayId) -> Result<GammaRamp, BackendError>;
    fn write_ramp(&mut self, display: &DisplayId, ramp: &GammaRamp) -> Result<(), BackendError>;
}
