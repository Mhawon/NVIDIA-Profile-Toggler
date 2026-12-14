//! Platform-independent model and logic: profiles, settings, hotkey actions.
//!
//! Nothing in this crate talks to the OS, so it is fully testable on any platform.

pub mod curve;
pub mod profile;

pub use curve::GammaRamp;
pub use profile::{ColorSettings, Profile, ValidationError};
