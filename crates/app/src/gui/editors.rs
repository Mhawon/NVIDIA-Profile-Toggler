//! Profile and hotkey editors (UI thread).

use std::rc::Rc;
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

use npt_core::{
    Action, ColorSettings, DEFAULT_PROFILE, Displays, GammaRamp, Hotkey, HotkeyBinding,
};
use npt_engine::service::Command;
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{ComponentHandle, Image, Model, ModelRc, SharedPixelBuffer, VecModel};
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};

use super::preview::{Frame, Preview, Request};
use super::{App, with_app};
use crate::Choice;

/// Longest wait for the engine to confirm a change.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

pub enum Editor {
    None,
    Profile {
        original: Option<String>,
        displays: Rc<VecModel<Choice>>,
        /// The unsaved settings are applied to the real displays.
        live: bool,
    },
    Hotkey {
        original: Option<Hotkey>,
        keys: Option<Hotkey>,
        capturing: bool,
        modifiers: ModifiersState,
        /// Profile ids in the order of the combo boxes ("default" first).
        profile_ids: Vec<String>,
        cycle: Rc<VecModel<Choice>>,
    },
}

const PAGE_HOME: i32 = 0;
const PAGE_PROFILE: i32 = 1;
const PAGE_HOTKEY: i32 = 2;

impl App {
    /// Sends a command that answers, and waits for the answer.
    fn request<T>(&self, make: impl FnOnce(Sender<T>) -> Command) -> Result<T, String> {
        let (tx, rx) = mpsc::channel();
        self.service.send(make(tx));
        rx.recv_timeout(REQUEST_TIMEOUT)
            .map_err(|_| "the engine did not answer in time".to_owned())
    }

    pub(super) fn close_editor(&mut self) {
        match std::mem::replace(&mut self.editor, Editor::None) {
            Editor::Profile { live, .. } => {
                if live {
                    self.service.send(Command::EndPreview);
                }
                self.stop_simulation();
            }
            Editor::Hotkey { .. } => self.service.send(Command::SuspendHotkeys(false)),
            _ => {}
        }
        self.window.set_page(PAGE_HOME);
    }

    // --- Profiles ---------------------------------------------------------------

    pub(super) fn open_profile_editor(&mut self, id: Option<String>) {
        self.close_editor();
        let profile = id
            .as_deref()
            .and_then(|id| self.status.profiles.iter().find(|p| p.id == id));
        let (name, color, targets) = match profile {
            Some(p) => (p.name.clone(), p.color, p.displays.clone()),
            None => (String::new(), ColorSettings::NEUTRAL, Displays::All),
        };

        // Connected displays, then displays the profile names that are not connected.
        let mut choices: Vec<Choice> = self
            .status
            .displays
            .iter()
            .map(|d| Choice {
                id: d.id.0.clone().into(),
                name: format!("{} ({})", d.name, d.id).into(),
                checked: targets.includes(&d.id.0),
            })
            .collect();
        if let Displays::Only(ids) = &targets {
            for id in ids {
                if !choices.iter().any(|c| c.id.as_str() == id) {
                    choices.push(Choice {
                        id: id.clone().into(),
                        name: format!("{id} (not connected)").into(),
                        checked: true,
                    });
                }
            }
        }
        let displays = Rc::new(VecModel::from(choices));

        let w = &self.window;
        w.set_pe_is_new(profile.is_none());
        w.set_pe_name(name.into());
        w.set_pe_vibrance(color.vibrance.into());
        w.set_pe_brightness(color.brightness * 100.0);
        w.set_pe_contrast(color.contrast * 100.0);
        w.set_pe_gamma(color.gamma);
        w.set_pe_all_displays(matches!(targets, Displays::All));
        w.set_pe_displays(ModelRc::from(displays.clone()));
        w.set_pe_live(false);
        w.set_pe_error("".into());
        w.set_page(PAGE_PROFILE);
        self.editor = Editor::Profile {
            original: profile.map(|p| p.id.clone()),
            displays,
            live: false,
        };
        self.on_profile_changed();
    }

    fn profile_values(&self) -> Option<(ColorSettings, Displays)> {
        let Editor::Profile { displays, .. } = &self.editor else {
            return None;
        };
        let w = &self.window;
        let color = ColorSettings {
            vibrance: w.get_pe_vibrance().round().clamp(0.0, 100.0) as u8,
            brightness: (w.get_pe_brightness() / 100.0).clamp(0.0, 1.0),
            contrast: (w.get_pe_contrast() / 100.0).clamp(0.0, 1.0),
            gamma: ((w.get_pe_gamma() * 100.0).round() / 100.0).clamp(0.4, 2.8),
        };
        let targets = if w.get_pe_all_displays() {
            Displays::All
        } else {
            Displays::Only(
                displays
                    .iter()
                    .filter(|c| c.checked)
                    .map(|c| c.id.to_string())
                    .collect(),
            )
        };
        Some((color, targets))
    }

    pub(super) fn on_profile_changed(&mut self) {
        let Some((color, targets)) = self.profile_values() else {
            return;
        };
        self.window.set_pe_curve(curve_path(&color).into());
        let want_live = self.window.get_pe_live();
        let Editor::Profile { live, .. } = &mut self.editor else {
            return;
        };
        let was_live = std::mem::replace(live, want_live);
        if want_live {
            self.stop_simulation();
            self.service.send(Command::Preview {
                color,
                displays: targets,
            });
        } else {
            if was_live {
                self.service.send(Command::EndPreview);
            }
            self.simulate(Request {
                color,
                targets,
                window_display: self.window_display(),
            });
        }
    }

    /// GDI name of the display the window is on.
    fn window_display(&self) -> Option<String> {
        self.window
            .window()
            .with_winit_window(|w| w.current_monitor().and_then(|m| m.name()))
            .flatten()
    }

    fn simulate(&mut self, request: Request) {
        if self.preview.is_none() {
            let deliver = |frame| {
                let _ = slint::invoke_from_event_loop(move || {
                    with_app(|app| app.on_preview_frame(frame));
                });
            };
            match Preview::spawn(deliver) {
                Ok(preview) => self.preview = Some(preview),
                Err(e) => {
                    tracing::warn!("cannot start the preview: {e}");
                    self.window
                        .set_pe_preview_note(format!("Preview not available: {e}").into());
                }
            }
        }
        if let Some(preview) = &self.preview {
            preview.show(request);
        }
    }

    fn stop_simulation(&mut self) {
        if let Some(preview) = &self.preview {
            preview.stop();
        }
        self.window.set_pe_preview_image(Image::default());
        self.window.set_pe_preview_note("".into());
    }

    fn on_preview_frame(&mut self, frame: Result<Frame, String>) {
        // Frames may still arrive after the preview was stopped.
        if !matches!(self.editor, Editor::Profile { live: false, .. }) {
            return;
        }
        let w = &self.window;
        match frame {
            Ok(frame) => {
                w.set_pe_preview_image(Image::from_rgba8(SharedPixelBuffer::clone_from_slice(
                    &frame.rgba,
                    frame.width,
                    frame.height,
                )));
                w.set_pe_preview_note(
                    format!(
                        "Approximate result on {}. Your screen is not changed.",
                        frame.source
                    )
                    .into(),
                );
                // Moved to another display: its own colors must be compensated for instead.
                if self.window_display() != frame.window_display {
                    self.on_profile_changed();
                }
            }
            Err(e) => {
                w.set_pe_preview_image(Image::default());
                w.set_pe_preview_note(format!("Preview not available: {e}").into());
            }
        }
    }

    pub(super) fn on_profile_display_toggled(&mut self, index: usize, on: bool) {
        if let Editor::Profile { displays, .. } = &self.editor
            && let Some(mut row) = displays.row_data(index)
        {
            row.checked = on;
            displays.set_row_data(index, row);
        }
        self.on_profile_changed();
    }

    pub(super) fn neutral_profile(&mut self) {
        let n = ColorSettings::NEUTRAL;
        let w = &self.window;
        w.set_pe_vibrance(n.vibrance.into());
        w.set_pe_brightness(n.brightness * 100.0);
        w.set_pe_contrast(n.contrast * 100.0);
        w.set_pe_gamma(n.gamma);
        self.on_profile_changed();
    }

    pub(super) fn save_profile(&mut self) {
        let Some((color, displays)) = self.profile_values() else {
            return;
        };
        let Editor::Profile { original, .. } = &self.editor else {
            return;
        };
        let original = original.clone();
        let name = self.window.get_pe_name().to_string();
        match self
            .request(|reply| Command::SaveProfile {
                original,
                name,
                color,
                displays,
                reply,
            })
            .and_then(|r| r)
        {
            Ok(_) => self.close_editor(),
            Err(e) => self.window.set_pe_error(capitalize(&e).into()),
        }
    }

    pub(super) fn delete_profile(&mut self) {
        let Editor::Profile {
            original: Some(id), ..
        } = &self.editor
        else {
            return;
        };
        let id = id.clone();
        match self
            .request(|reply| Command::DeleteProfile { id, reply })
            .and_then(|r| r)
        {
            Ok(()) => self.close_editor(),
            Err(e) => self.window.set_pe_error(capitalize(&e).into()),
        }
    }

    // --- Hotkeys ----------------------------------------------------------------

    pub(super) fn open_hotkey_editor(&mut self, index: Option<usize>) {
        self.close_editor();
        let binding = index
            .and_then(|i| self.status.hotkeys.get(i))
            .map(|h| h.binding.clone());

        let mut profile_ids = vec![DEFAULT_PROFILE.to_owned()];
        let mut names = vec![slint::SharedString::from("Default")];
        for p in &self.status.profiles {
            profile_ids.push(p.id.clone());
            names.push(p.name.clone().into());
        }
        let position = |id: &str| profile_ids.iter().position(|p| p == id).unwrap_or(0) as i32;

        let (action, first, second, cycle_ids): (i32, i32, i32, Vec<String>) =
            match binding.as_ref().map(|b| &b.action) {
                Some(Action::Switch(p)) => (0, position(p), 0, Vec::new()),
                Some(Action::Toggle([a, b])) => (1, position(a), position(b), Vec::new()),
                Some(Action::Cycle(list)) => (2, 0, 0, list.clone()),
                Some(Action::Reset) => (3, 0, 0, Vec::new()),
                // New: the usual "toggle Default and my profile".
                None => (1, 0, profile_ids.len().min(2) as i32 - 1, Vec::new()),
            };
        // Cycle order: the configured order first, then the other profiles unchecked.
        let mut cycle: Vec<Choice> = cycle_ids
            .iter()
            .filter_map(|id| {
                let i = profile_ids.iter().position(|p| p == id)?;
                Some(Choice {
                    id: id.clone().into(),
                    name: names[i].clone(),
                    checked: true,
                })
            })
            .collect();
        for (id, name) in profile_ids.iter().zip(&names) {
            if !cycle.iter().any(|c| c.id.as_str() == id) {
                cycle.push(Choice {
                    id: id.clone().into(),
                    name: name.clone(),
                    checked: false,
                });
            }
        }
        let cycle = Rc::new(VecModel::from(cycle));

        let w = &self.window;
        w.set_he_is_new(binding.is_none());
        w.set_he_keys(
            binding
                .as_ref()
                .map(|b| b.keys.to_string())
                .unwrap_or_default()
                .into(),
        );
        w.set_he_capturing(binding.is_none());
        w.set_he_profile_names(ModelRc::new(VecModel::from(names)));
        w.set_he_cycle(ModelRc::from(cycle.clone()));
        w.set_he_action(action);
        w.set_he_first(first);
        w.set_he_second(second.max(0));
        w.set_he_error("".into());
        w.set_page(PAGE_HOTKEY);
        self.service.send(Command::SuspendHotkeys(true));
        self.editor = Editor::Hotkey {
            original: binding.as_ref().map(|b| b.keys.clone()),
            keys: binding.map(|b| b.keys),
            capturing: index.is_none(),
            modifiers: ModifiersState::empty(),
            profile_ids,
            cycle,
        };
    }

    pub(super) fn start_capture(&mut self) {
        if let Editor::Hotkey { capturing, .. } = &mut self.editor {
            *capturing = true;
            self.window.set_he_capturing(true);
            self.window.set_he_error("".into());
        }
    }

    pub(super) fn on_cycle_toggled(&mut self, index: usize, on: bool) {
        if let Editor::Hotkey { cycle, .. } = &self.editor
            && let Some(mut row) = cycle.row_data(index)
        {
            row.checked = on;
            cycle.set_row_data(index, row);
        }
    }

    /// Captures a key press for the hotkey editor. Returns whether it was consumed.
    pub(super) fn on_window_event(&mut self, event: &WindowEvent) -> EventResult {
        let Editor::Hotkey {
            keys,
            capturing,
            modifiers,
            ..
        } = &mut self.editor
        else {
            return EventResult::Propagate;
        };
        match event {
            WindowEvent::ModifiersChanged(m) => {
                *modifiers = m.state();
                EventResult::Propagate
            }
            WindowEvent::KeyboardInput { event, .. } if *capturing => {
                if event.state != ElementState::Pressed {
                    return EventResult::PreventDefault;
                }
                let PhysicalKey::Code(code) = event.physical_key else {
                    return EventResult::PreventDefault;
                };
                if is_modifier(code) {
                    return EventResult::PreventDefault;
                }
                let m = *modifiers;
                if code == KeyCode::Escape && m.is_empty() {
                    *capturing = false;
                    self.window.set_he_capturing(false);
                    return EventResult::PreventDefault;
                }
                // winit names physical keys after the W3C codes used by the hotkey table.
                let name = format!("{code:?}");
                match Hotkey::from_code(
                    &name,
                    m.control_key(),
                    m.alt_key(),
                    m.shift_key(),
                    m.super_key(),
                ) {
                    Ok(hotkey) => {
                        self.window.set_he_keys(hotkey.to_string().into());
                        self.window.set_he_error("".into());
                        *keys = Some(hotkey);
                        *capturing = false;
                        self.window.set_he_capturing(false);
                    }
                    Err(e) => self.window.set_he_error(capitalize(&e.to_string()).into()),
                }
                EventResult::PreventDefault
            }
            _ => EventResult::Propagate,
        }
    }

    pub(super) fn save_hotkey(&mut self) {
        let Editor::Hotkey {
            original,
            keys,
            profile_ids,
            cycle,
            ..
        } = &self.editor
        else {
            return;
        };
        let Some(keys) = keys.clone() else {
            self.window
                .set_he_error("Click the key box and press a key combination first.".into());
            return;
        };
        let w = &self.window;
        let pick = |index: i32| profile_ids.get(index.max(0) as usize).cloned();
        let action = match w.get_he_action() {
            0 => pick(w.get_he_first()).map(Action::Switch),
            1 => pick(w.get_he_first())
                .zip(pick(w.get_he_second()))
                .map(|(a, b)| Action::Toggle([a, b])),
            2 => Some(Action::Cycle(
                cycle
                    .iter()
                    .filter(|c| c.checked)
                    .map(|c| c.id.to_string())
                    .collect(),
            )),
            _ => Some(Action::Reset),
        };
        let Some(action) = action else {
            w.set_he_error("Choose a profile.".into());
            return;
        };
        let original = original.clone();
        match self
            .request(|reply| Command::SaveHotkey {
                original,
                binding: HotkeyBinding { keys, action },
                reply,
            })
            .and_then(|r| r)
        {
            Ok(()) => self.close_editor(),
            Err(e) => self.window.set_he_error(capitalize(&e).into()),
        }
    }

    pub(super) fn delete_hotkey(&mut self) {
        let Editor::Hotkey {
            original: Some(keys),
            ..
        } = &self.editor
        else {
            return;
        };
        let keys = keys.clone();
        match self
            .request(|reply| Command::DeleteHotkey { keys, reply })
            .and_then(|r| r)
        {
            Ok(()) => self.close_editor(),
            Err(e) => self.window.set_he_error(capitalize(&e).into()),
        }
    }
}

fn is_modifier(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::ControlLeft
            | KeyCode::ControlRight
            | KeyCode::AltLeft
            | KeyCode::AltRight
            | KeyCode::ShiftLeft
            | KeyCode::ShiftRight
            | KeyCode::SuperLeft
            | KeyCode::SuperRight
    )
}

/// SVG path of the profile's curve in a 100×100 box (input → output, origin bottom-left).
fn curve_path(color: &ColorSettings) -> String {
    let ramp = GammaRamp::from_settings(color);
    let channel = ramp.channels()[0];
    let last = channel.len() - 1;
    let mut path = String::new();
    for i in (0..=last).step_by(5).chain([last]) {
        let x = i as f32 * 100.0 / last as f32;
        let y = 100.0 - f32::from(channel[i]) * 100.0 / 65535.0;
        path.push_str(if path.is_empty() { "M " } else { " L " });
        path.push_str(&format!("{x:.1} {y:.1}"));
    }
    path
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}
