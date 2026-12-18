//! Simulated preview for the profile editor: a small copy of the screen, refreshed about
//! once per second, with the profile's colors computed in software.
//!
//! Screen captures contain neither the gamma ramp nor digital vibrance, so the result can
//! be computed without touching the display. The display that shows our window does apply
//! its current settings to the picture, though, so these are read and compensated for.
//!
//! Everything runs on its own thread, which only ever reads display state: writing stays
//! the privilege of the engine.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use npt_core::simulate::{self, Look, vibrance_saturation};
use npt_core::{ColorSettings, Displays, GammaRamp};
use npt_display::windows::WindowsBackend;
use npt_display::windows::capture::{Capture, capture_display};
use npt_display::{ColorBackend, ColorMode, DisplayInfo};

const REFRESH: Duration = Duration::from_secs(1);
/// Large enough to stay sharp on high-DPI screens, small enough to render instantly.
const MAX_WIDTH: u32 = 640;

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub color: ColorSettings,
    pub targets: Displays,
    /// GDI name of the display our window is on.
    pub window_display: Option<String>,
}

pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Name of the captured display.
    pub source: String,
    /// [`Request::window_display`] this was rendered for.
    pub window_display: Option<String>,
}

/// Handle to the preview thread. The thread stops when the handle is dropped.
pub struct Preview {
    tx: Sender<Option<Request>>,
}

impl Preview {
    /// `deliver` is called on the preview thread.
    pub fn spawn(
        deliver: impl Fn(Result<Frame, String>) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("preview".into())
            .spawn(move || run(&rx, &deliver))?;
        Ok(Self { tx })
    }

    /// Starts the preview, or updates what it shows.
    pub fn show(&self, request: Request) {
        let _ = self.tx.send(Some(request));
    }

    pub fn stop(&self) {
        let _ = self.tx.send(None);
    }
}

/// A capture with what is needed to render it for any settings.
struct Shot {
    capture: Capture,
    source: DisplayInfo,
    /// What the display showing our window does to the picture.
    screen: Look,
}

fn run(rx: &Receiver<Option<Request>>, deliver: &dyn Fn(Result<Frame, String>)) {
    // Kept until the thread ends: loading the driver library again and again is slow.
    let mut backend = WindowsBackend::new();
    let mut current: Option<Request> = None;
    let mut shot: Result<Shot, String> = Err(String::new());
    let mut next_shot = Instant::now();
    loop {
        let message = if current.is_some() {
            match rx.recv_timeout(next_shot.saturating_duration_since(Instant::now())) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(message) => Some(message),
                Err(_) => return,
            }
        };
        if let Some(mut latest) = message {
            // Slider drags come in bursts: only the latest values matter.
            while let Ok(newer) = rx.try_recv() {
                latest = newer;
            }
            let same_screens = match (&current, &latest) {
                (Some(a), Some(b)) => {
                    a.targets == b.targets && a.window_display == b.window_display
                }
                _ => false,
            };
            if !same_screens {
                next_shot = Instant::now();
            }
            current = latest;
        }
        let Some(request) = &current else {
            // Do not keep a picture of the screen around.
            shot = Err(String::new());
            continue;
        };
        if Instant::now() >= next_shot {
            shot = take_shot(&mut backend, request);
            next_shot = Instant::now() + REFRESH;
        }
        deliver(match &shot {
            Ok(shot) => Ok(render(shot, request)),
            Err(e) => Err(e.clone()),
        });
    }
}

fn take_shot(backend: &mut WindowsBackend, request: &Request) -> Result<Shot, String> {
    let displays = backend.displays().map_err(|e| e.to_string())?;
    let source = displays
        .iter()
        .filter(|d| request.targets.includes(&d.id.0))
        .max_by_key(|d| d.primary)
        .ok_or("None of the selected displays is connected.")?
        .clone();
    let window_display = displays
        .iter()
        .find(|d| Some(&d.gdi_name) == request.window_display.as_ref())
        .or_else(|| displays.iter().find(|d| d.primary));
    let screen = window_display.map_or_else(Look::neutral, |d| current_look(backend, d));
    let capture = capture_display(&source.gdi_name, MAX_WIDTH)?;
    Ok(Shot {
        capture,
        source,
        screen,
    })
}

/// What `display` currently does to the colors it is sent.
fn current_look(backend: &mut WindowsBackend, display: &DisplayInfo) -> Look {
    let level = backend.read_vibrance(&display.id).ok();
    let ramp = backend.read_ramp(&display.id).ok();
    look(display, level, ramp)
}

fn look(display: &DisplayInfo, vibrance: Option<i32>, ramp: Option<GammaRamp>) -> Look {
    Look {
        saturation: match (vibrance, display.vibrance) {
            (Some(level), Some(r)) => vibrance_saturation(r.clamp(level), r.min, r.default),
            _ => 1.0,
        },
        ramp: ramp
            // Curves have no effect in HDR.
            .filter(|_| display.gamma_ramp && display.color_mode != ColorMode::Hdr)
            .unwrap_or_else(GammaRamp::identity),
    }
}

fn render(shot: &Shot, request: &Request) -> Frame {
    let target = look(
        &shot.source,
        Some(request.color.vibrance.into()),
        Some(GammaRamp::from_settings(&request.color)),
    );
    Frame {
        width: shot.capture.width,
        height: shot.capture.height,
        rgba: simulate::render(&shot.capture.bgra, &target, &shot.screen),
        source: shot.source.name.clone(),
        window_display: request.window_display.clone(),
    }
}
