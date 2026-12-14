use anyhow::{Context, Result};
use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent,
    WaitForSingleObject,
};
use windows::core::HSTRING;

use crate::{ACTIVATE_EVENT_NAME, INSTANCE_MUTEX_NAME};

/// Holds the single-instance mutex for as long as it is alive.
pub struct SingleInstance {
    mutex: HANDLE,
    activate: Option<HANDLE>,
}

// SAFETY: kernel object handles may be used from any thread.
unsafe impl Send for SingleInstance {}

impl SingleInstance {
    /// Returns `Ok(None)` when another instance already owns the mutex.
    pub fn acquire() -> Result<Option<Self>> {
        // SAFETY: the name is a valid null-terminated wide string for the duration of the call.
        let mutex = unsafe { CreateMutexW(None, true, &HSTRING::from(INSTANCE_MUTEX_NAME)) }
            .context("CreateMutexW failed")?;
        // SAFETY: GetLastError has no preconditions; it reads the error set by CreateMutexW.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            // SAFETY: handle was just returned by CreateMutexW and is owned here.
            unsafe { CloseHandle(mutex) }.ok();
            return Ok(None);
        }
        // SAFETY: as above; an auto-reset event, initially unset.
        let activate =
            unsafe { CreateEventW(None, false, false, &HSTRING::from(ACTIVATE_EVENT_NAME)) }
                .inspect_err(|err| tracing::warn!("activation event unavailable: {err}"))
                .ok();
        Ok(Some(Self { mutex, activate }))
    }

    /// Asks the running instance to show its window. Returns false if it could not be reached.
    pub fn activate_existing() -> bool {
        // The other instance creates its event just after its mutex: give it a moment
        // in case both are starting at the same time.
        let name = HSTRING::from(ACTIVATE_EVENT_NAME);
        let mut event = None;
        for _ in 0..20 {
            // SAFETY: valid name; the handle is closed below.
            if let Ok(e) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &name) } {
                event = Some(e);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let Some(event) = event else {
            return false;
        };
        // SAFETY: event is a valid handle we own.
        let ok = unsafe { SetEvent(event) }.is_ok();
        // SAFETY: closed exactly once.
        unsafe { CloseHandle(event) }.ok();
        ok
    }

    /// Calls `on_activate` (on a background thread) each time a second instance starts.
    pub fn listen(&self, on_activate: impl Fn() + Send + 'static) {
        let Some(event) = self.activate else { return };
        let event = event.0 as isize;
        let spawned = std::thread::Builder::new()
            .name("activation".into())
            .spawn(move || {
                // SAFETY: the event handle lives as long as the process: SingleInstance is
                // kept until exit and the thread dies with the process.
                while unsafe { WaitForSingleObject(HANDLE(event as _), INFINITE) } == WAIT_OBJECT_0
                {
                    on_activate();
                }
            });
        if let Err(err) = spawned {
            tracing::warn!("cannot listen for activation: {err}");
        }
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        // SAFETY: the handles are owned by this value and closed exactly once.
        unsafe { CloseHandle(self.mutex) }.ok();
    }
}

/// The app is a GUI-subsystem executable, so it has no console. When it is started
/// from a terminal for a command-line action, attach to that terminal so output shows.
/// Harmless if there is no parent console or output is already redirected.
pub fn attach_parent_console() {
    // SAFETY: no preconditions; failure just means there is no console to attach to.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}
