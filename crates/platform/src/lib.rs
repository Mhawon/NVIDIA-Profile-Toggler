//! Windows integration. Compiles to stubs on other platforms so that the
//! platform-independent crates can be checked and tested anywhere.

pub mod paths;
#[cfg(windows)]
mod windows_impl;

#[cfg(windows)]
pub use windows_impl::{SingleInstance, attach_parent_console};

/// Name of the system-wide mutex that guards against a second running instance.
pub const INSTANCE_MUTEX_NAME: &str = "Local\\NvidiaProfileToggler.SingleInstance";
