//! Windows integration. Compiles to stubs on other platforms so that the
//! platform-independent crates can be checked and tested anywhere.

pub mod keys;
pub mod paths;
#[cfg(windows)]
pub mod windows;

#[cfg(windows)]
pub use windows::{SingleInstance, SystemEvent, SystemEvents, attach_parent_console};

/// Name of the session-wide mutex that guards against a second running instance.
pub const INSTANCE_MUTEX_NAME: &str = "Local\\NvidiaProfileToggler.SingleInstance";
/// Event a second instance sets to ask the running one to show its window.
pub const ACTIVATE_EVENT_NAME: &str = "Local\\NvidiaProfileToggler.Activate";
