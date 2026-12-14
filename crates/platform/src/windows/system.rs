//! A hidden window on its own thread that receives what the app reacts to while in the
//! background: global hotkeys, display changes, resume from sleep, session unlock and
//! log-off/shutdown.
//!
//! It is a real top-level window (never shown) rather than a message-only window:
//! `WM_DISPLAYCHANGE` and `WM_POWERBROADCAST` are broadcast to top-level windows only.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

use anyhow::{Context, Result};
use npt_core::Hotkey;
use windows::Win32::Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, MSG,
    PBT_APMRESUMEAUTOMATIC, PostMessageW, PostQuitMessage, RegisterClassExW, TranslateMessage,
    WM_APP, WM_DESTROY, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_HOTKEY, WM_POWERBROADCAST,
    WM_QUERYENDSESSION, WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
    WTS_CONSOLE_CONNECT, WTS_SESSION_UNLOCK,
};
use windows::core::w;

use crate::keys::virtual_key;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemEvent {
    /// The hotkey at `index` of the list registered as `generation` was pressed.
    Hotkey {
        generation: u32,
        index: usize,
    },
    /// Result of [`SystemEvents::register_hotkeys`], one entry per hotkey, in order.
    HotkeysRegistered {
        generation: u32,
        results: Vec<Result<(), String>>,
    },
    /// Resolution, monitor or arrangement change.
    DisplayChanged,
    Resumed,
    Unlocked,
    /// Windows is logging off or shutting down. The handler must finish its cleanup
    /// before returning: the process may be terminated right after.
    EndSession,
}

const WM_APP_REGISTER: u32 = WM_APP + 1;
const WM_APP_QUIT: u32 = WM_APP + 2;

type Handler = Rc<dyn Fn(SystemEvent)>;
/// Next hotkey list to register, with its generation.
type PendingHotkeys = Arc<Mutex<Option<(u32, Vec<Hotkey>)>>>;

struct State {
    handler: Handler,
    pending: PendingHotkeys,
    registered: i32,
    generation: u32,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Owns the hidden window thread. Dropping it unregisters everything and stops the thread.
pub struct SystemEvents {
    hwnd: isize,
    pending: PendingHotkeys,
    thread: Option<JoinHandle<()>>,
}

impl SystemEvents {
    /// Starts the thread. `handler` runs on it, one event at a time.
    pub fn start(handler: impl Fn(SystemEvent) + Send + 'static) -> Result<Self> {
        let pending: PendingHotkeys = Arc::default();
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread_pending = pending.clone();
        let thread = std::thread::Builder::new()
            .name("system-events".into())
            .spawn(move || {
                let hwnd = match create_window() {
                    Ok(hwnd) => hwnd,
                    Err(err) => {
                        let _ = ready_tx.send(Err(err));
                        return;
                    }
                };
                STATE.with_borrow_mut(|s| {
                    *s = Some(State {
                        handler: Rc::new(handler),
                        pending: thread_pending,
                        registered: 0,
                        generation: 0,
                    })
                });
                let _ = ready_tx.send(Ok(hwnd.0 as isize));
                run_message_loop();
                STATE.with_borrow_mut(|s| *s = None);
            })
            .context("spawning the system events thread")?;
        let hwnd = ready_rx
            .recv()
            .context("system events thread stopped during startup")??;
        Ok(Self {
            hwnd,
            pending,
            thread: Some(thread),
        })
    }

    /// Replaces the registered hotkeys. Results arrive as [`SystemEvent::HotkeysRegistered`].
    /// `generation` tags the list, so that presses and results can be matched to it even
    /// when the list changes while the previous one is still registered.
    pub fn register_hotkeys(&self, generation: u32, hotkeys: Vec<Hotkey>) {
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = Some((generation, hotkeys));
        self.post(WM_APP_REGISTER);
    }

    fn post(&self, msg: u32) {
        // SAFETY: posting to a window owned by our thread; a stale handle just fails.
        if let Err(err) =
            unsafe { PostMessageW(Some(HWND(self.hwnd as _)), msg, WPARAM(0), LPARAM(0)) }
        {
            tracing::warn!("cannot reach the system events window: {err}");
        }
    }
}

impl Drop for SystemEvents {
    fn drop(&mut self) {
        self.post(WM_APP_QUIT);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn create_window() -> Result<HWND> {
    // SAFETY: plain Win32 calls with valid, static arguments.
    unsafe {
        let instance = GetModuleHandleW(None).context("GetModuleHandleW")?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: w!("NvidiaProfileToggler.SystemEvents"),
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 {
            anyhow::bail!(
                "RegisterClassExW failed: {}",
                windows::core::Error::from_thread()
            );
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("NvidiaProfileToggler.SystemEvents"),
            w!("NVIDIA Profile Toggler"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .context("CreateWindowExW")?;
        if let Err(err) = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) {
            tracing::warn!("session unlock notifications unavailable: {err}");
        }
        Ok(hwnd)
    }
}

fn run_message_loop() {
    let mut msg = MSG::default();
    // SAFETY: standard message loop on the thread that owns the window.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Calls the handler without holding the state borrow, so it may take as long as it needs.
fn emit(event: SystemEvent) {
    let handler = STATE.with_borrow(|s| s.as_ref().map(|s| s.handler.clone()));
    if let Some(handler) = handler {
        handler(event);
    }
}

fn modifiers(hotkey: &Hotkey) -> HOT_KEY_MODIFIERS {
    let mut m = MOD_NOREPEAT;
    for (on, flag) in [
        (hotkey.ctrl, MOD_CONTROL),
        (hotkey.alt, MOD_ALT),
        (hotkey.shift, MOD_SHIFT),
        (hotkey.win, MOD_WIN),
    ] {
        if on {
            m |= flag;
        }
    }
    m
}

fn register_pending(hwnd: HWND) {
    let Some((generation, hotkeys, previous)) = STATE.with_borrow_mut(|s| {
        let s = s.as_mut()?;
        let (generation, hotkeys) = s.pending.lock().unwrap_or_else(|e| e.into_inner()).take()?;
        s.generation = generation;
        Some((generation, hotkeys, std::mem::replace(&mut s.registered, 0)))
    }) else {
        return;
    };
    unregister(hwnd, previous);
    let results: Vec<Result<(), String>> = hotkeys
        .iter()
        .enumerate()
        .map(|(i, hotkey)| {
            let vk = virtual_key(hotkey.key)
                .ok_or_else(|| format!("{} is not supported by Windows hotkeys", hotkey.key))?;
            // SAFETY: hwnd belongs to this thread; ids are 1-based and unique.
            unsafe { RegisterHotKey(Some(hwnd), i as i32 + 1, modifiers(hotkey), vk) }.map_err(
                |err| {
                    if err.code() == ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult() {
                        "already used by another application".to_owned()
                    } else {
                        err.message()
                    }
                },
            )
        })
        .collect();
    STATE.with_borrow_mut(|s| {
        if let Some(s) = s.as_mut() {
            s.registered = hotkeys.len() as i32;
        }
    });
    emit(SystemEvent::HotkeysRegistered {
        generation,
        results,
    });
}

fn unregister(hwnd: HWND, count: i32) {
    for id in 1..=count {
        // SAFETY: unregistering an id that may or may not be registered is harmless.
        let _ = unsafe { UnregisterHotKey(Some(hwnd), id) };
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_HOTKEY => {
            let generation = STATE.with_borrow(|s| s.as_ref().map_or(0, |s| s.generation));
            if let Some(index) = wparam.0.checked_sub(1) {
                emit(SystemEvent::Hotkey { generation, index });
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            emit(SystemEvent::DisplayChanged);
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            if wparam.0 as u32 == PBT_APMRESUMEAUTOMATIC {
                emit(SystemEvent::Resumed);
            }
            LRESULT(1)
        }
        WM_WTSSESSION_CHANGE => {
            if matches!(wparam.0 as u32, WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT) {
                emit(SystemEvent::Unlocked);
            }
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                emit(SystemEvent::EndSession);
            }
            LRESULT(0)
        }
        WM_APP_REGISTER => {
            register_pending(hwnd);
            LRESULT(0)
        }
        WM_APP_QUIT => {
            let registered = STATE.with_borrow(|s| s.as_ref().map_or(0, |s| s.registered));
            unregister(hwnd, registered);
            // SAFETY: hwnd is our window, destroyed once on its own thread.
            unsafe {
                let _ = WTSUnRegisterSessionNotification(hwnd);
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends this thread's message loop.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: default handling with the arguments we received.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn registers_hotkeys_and_stops_cleanly() {
        let (tx, rx) = mpsc::channel();
        let events = SystemEvents::start(move |event| {
            let _ = tx.send(event);
        })
        .unwrap();
        // Unusual combinations, unlikely to be taken on a developer machine.
        events.register_hotkeys(
            1,
            vec![
                "Ctrl+Alt+Shift+F24".parse().unwrap(),
                "Ctrl+Alt+Shift+F23".parse().unwrap(),
            ],
        );
        let event = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let SystemEvent::HotkeysRegistered {
            generation: 1,
            results,
        } = event
        else {
            panic!("unexpected {event:?}");
        };
        assert_eq!(results.len(), 2);
        // Registering the same set again releases the previous one first.
        events.register_hotkeys(2, vec!["Ctrl+Alt+Shift+F24".parse().unwrap()]);
        let event = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(
            event,
            SystemEvent::HotkeysRegistered { generation: 2, results } if results.len() == 1
        ));
        drop(events);
    }
}
