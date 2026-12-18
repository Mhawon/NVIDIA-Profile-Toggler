//! Platform-independent model and logic: profiles, settings, hotkey actions,
//! the validated "Default" state and file storage.
//!
//! Nothing in this crate talks to the display hardware, so it is fully testable on any platform.

pub mod action;
pub mod baseline;
pub mod config;
pub mod curve;
pub mod hotkey;
pub mod legacy;
pub mod profile;
pub mod session;
pub mod simulate;
pub mod store;

pub use action::{Action, DEFAULT_PROFILE};
pub use baseline::{Baseline, DisplayBaseline, StoredRamp};
pub use config::{Config, HotkeyBinding, Settings};
pub use curve::GammaRamp;
pub use hotkey::Hotkey;
pub use profile::{ColorSettings, Displays, Profile, ValidationError};
pub use session::Session;
