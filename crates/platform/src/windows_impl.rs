use anyhow::{Context, Result};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::HSTRING;

use crate::INSTANCE_MUTEX_NAME;

/// Holds the single-instance mutex for as long as it is alive.
pub struct SingleInstance(HANDLE);

impl SingleInstance {
    /// Returns `Ok(None)` when another instance already owns the mutex.
    pub fn acquire() -> Result<Option<Self>> {
        // SAFETY: the name is a valid null-terminated wide string for the duration of the call.
        let handle = unsafe { CreateMutexW(None, true, &HSTRING::from(INSTANCE_MUTEX_NAME)) }
            .context("CreateMutexW failed")?;
        // SAFETY: GetLastError has no preconditions; it reads the error set by CreateMutexW.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            // SAFETY: handle was just returned by CreateMutexW and is owned here.
            unsafe { CloseHandle(handle) }.ok();
            return Ok(None);
        }
        Ok(Some(Self(handle)))
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this value and closed exactly once.
        unsafe { CloseHandle(self.0) }.ok();
    }
}

/// The app is a GUI-subsystem executable, so it has no console. When it is started
/// from a terminal for a command-line action, attach to that terminal so output shows.
/// Harmless if there is no parent console or output is already redirected.
pub fn attach_parent_console() {
    // SAFETY: no preconditions; failure just means there is no console to attach to.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}
