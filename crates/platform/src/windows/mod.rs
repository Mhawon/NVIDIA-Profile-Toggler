pub mod autostart;
mod instance;
pub mod shell;
mod system;

pub use instance::{SingleInstance, attach_parent_console};
pub use system::{SystemEvent, SystemEvents};
