//! Profile and hotkey editors (UI thread).

use std::rc::Rc;
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

use npt_core::{ColorSettings, Displays, Hotkey, HotkeyBinding};
use npt_display::DisplayInfo;
use npt_engine::service::Command;
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};

use super::preview::{Frame, Preview, Request};
use super::{App, with_app};
use crate::scene::to_image;
use crate::view::{self, ActionKind, Picks, capitalize, keycaps};
use crate::{AppData, DisplayChoice, HotkeyForm, Page, ProfileForm};

/// Longest wait for the engine to confirm a change.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

pub enum Editor {
    None,
    Profile {
        original: Option<String>,
        displays: Rc<VecModel<DisplayChoice>>,
        /// The unsaved settings are applied to the real displays.
        live: bool,
    },
    Hotkey {
        original: Option<Hotkey>,
        keys: Option<Hotkey>,
        capturing: bool,
        modifiers: ModifiersState,
        picks: Picks,
    },
}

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
                self.window.global::<AppData>().set_page(Page::Profiles);
            }
            Editor::Hotkey { .. } => {
                self.service.send(Command::SuspendHotkeys(false));
                self.window.global::<HotkeyForm>().set_open(false);
            }
            Editor::None => {}
        }
    }

    // --- Profiles ---------------------------------------------------------------

    pub(super) fn open_profile_editor(&mut self, id: Option<String>) {
        self.close_editor();
        self.dismiss_message();
        let profile = id
            .as_deref()
            .and_then(|id| self.status.profiles.iter().find(|p| p.id == id));
        let (name, color, targets) = match profile {
            Some(p) => (p.name.clone(), p.color, p.displays.clone()),
            None => (String::new(), ColorSettings::NEUTRAL, Displays::All),
        };

        // Connected displays, then displays the profile names that are not connected.
        let mut choices: Vec<DisplayChoice> = self
            .status
            .displays
            .iter()
            .map(|d| DisplayChoice {
                id: d.id.0.clone().into(),
                name: display_label(&self.status.displays, d).into(),
                checked: targets.includes(&d.id.0),
            })
            .collect();
        if let Displays::Only(ids) = &targets {
            for id in ids {
                if !choices.iter().any(|c| c.id.as_str() == id) {
                    choices.push(DisplayChoice {
                        id: id.clone().into(),
                        name: format!("{id} (not connected)").into(),
                        checked: true,
                    });
                }
            }
        }
        let displays = Rc::new(VecModel::from(choices));

        let w = self.window.global::<ProfileForm>();
        w.set_is_new(profile.is_none());
        w.set_name(name.into());
        w.set_vibrance(color.vibrance.into());
        w.set_brightness(color.brightness * 100.0);
        w.set_contrast(color.contrast * 100.0);
        w.set_gamma(color.gamma);
        w.set_all_displays(matches!(targets, Displays::All));
        w.set_displays(ModelRc::from(displays.clone()));
        w.set_live(false);
        w.set_error("".into());
        self.window
            .global::<AppData>()
            .set_page(Page::ProfileEditor);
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
        let w = self.window.global::<ProfileForm>();
        let color = ColorSettings {
            vibrance: w.get_vibrance().round().clamp(0.0, 100.0) as u8,
            brightness: (w.get_brightness() / 100.0).clamp(0.0, 1.0),
            contrast: (w.get_contrast() / 100.0).clamp(0.0, 1.0),
            gamma: ((w.get_gamma() * 100.0).round() / 100.0).clamp(0.4, 2.8),
        };
        let targets = if w.get_all_displays() {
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
        let w = self.window.global::<ProfileForm>();
        w.set_curve(view::curve_path(&color).into());
        w.set_effect(view::effect(&color).into());
        let want_live = w.get_live();
        let sample = w.get_sample();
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
                sample,
                baseline: self.status.baseline.clone(),
                window_display: self.window_display(),
            });
        }
    }

    /// GDI name of the display the window is on.
    pub(super) fn window_display(&self) -> Option<String> {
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
                        .global::<ProfileForm>()
                        .set_note(format!("Preview not available: {e}").into());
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
        let w = self.window.global::<ProfileForm>();
        w.set_picture(Image::default());
        w.set_default_picture(Image::default());
        w.set_note("".into());
    }

    fn on_preview_frame(&mut self, frame: Result<Frame, String>) {
        // Frames may still arrive after the preview was stopped.
        if !matches!(self.editor, Editor::Profile { live: false, .. }) {
            return;
        }
        let w = self.window.global::<ProfileForm>();
        match frame {
            Ok(frame) => {
                w.set_picture(to_image(&frame.rgba, frame.width, frame.height));
                w.set_default_picture(to_image(&frame.default_rgba, frame.width, frame.height));
                w.set_note(
                    format!(
                        "Simulated for {}. Your real screen does not change while you edit.",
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
                w.set_picture(Image::default());
                w.set_note(format!("Preview not available: {e}").into());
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
        let w = self.window.global::<ProfileForm>();
        w.set_vibrance(n.vibrance.into());
        w.set_brightness(n.brightness * 100.0);
        w.set_contrast(n.contrast * 100.0);
        w.set_gamma(n.gamma);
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
        let name = self.window.global::<ProfileForm>().get_name().to_string();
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
            Err(e) => self
                .window
                .global::<ProfileForm>()
                .set_error(capitalize(&e).into()),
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
            Err(e) => self
                .window
                .global::<ProfileForm>()
                .set_error(capitalize(&e).into()),
        }
    }

    // --- Hotkeys ----------------------------------------------------------------

    pub(super) fn open_hotkey_editor(&mut self, index: Option<usize>) {
        self.close_editor();
        self.dismiss_message();
        let binding = index
            .and_then(|i| self.status.hotkeys.get(i))
            .map(|h| h.binding.clone());
        let picks = match &binding {
            Some(b) => Picks::from_action(&b.action),
            None => Picks::new(self.status.profiles.first().map(|p| p.id.as_str())),
        };

        let w = self.window.global::<HotkeyForm>();
        w.set_keys(keycaps(
            &binding
                .as_ref()
                .map(|b| b.keys.to_string())
                .unwrap_or_default(),
        ));
        w.set_capturing(binding.is_none());
        w.set_error("".into());
        self.service.send(Command::SuspendHotkeys(true));
        self.editor = Editor::Hotkey {
            original: binding.as_ref().map(|b| b.keys.clone()),
            capturing: binding.is_none(),
            keys: binding.map(|b| b.keys),
            modifiers: ModifiersState::empty(),
            picks,
        };
        self.refresh_hotkey_editor();
        w.set_open(true);
        self.window.global::<AppData>().set_page(Page::Hotkeys);
    }

    /// Follows changes of the profiles and of the hotkey list while the editor is open.
    pub(super) fn refresh_hotkey_editor(&self) {
        let Editor::Hotkey {
            original, picks, ..
        } = &self.editor
        else {
            return;
        };
        let row = original
            .as_ref()
            .and_then(|keys| {
                self.status
                    .hotkeys
                    .iter()
                    .position(|h| h.binding.keys == *keys)
            })
            .map_or(-1, |i| i as i32);
        self.window.global::<HotkeyForm>().set_row(row);
        view::show_picks(&self.window, picks);
    }

    pub(super) fn start_capture(&mut self) {
        if let Editor::Hotkey { capturing, .. } = &mut self.editor {
            *capturing = true;
            let w = self.window.global::<HotkeyForm>();
            w.set_capturing(true);
            w.set_error("".into());
        }
    }

    pub(super) fn on_action_picked(&mut self, index: i32) {
        if let Editor::Hotkey { picks, .. } = &mut self.editor {
            picks.kind = ActionKind::from_index(index);
        }
        self.on_picks_changed();
    }

    pub(super) fn on_profile_picked(&mut self, index: usize) {
        let profiles = self.window.global::<AppData>().get_profiles();
        if let Editor::Hotkey { picks, .. } = &mut self.editor
            && let Some(profile) = profiles.row_data(index)
        {
            picks.pick(&profile.id);
        }
        self.on_picks_changed();
    }

    fn on_picks_changed(&self) {
        self.window.global::<HotkeyForm>().set_error("".into());
        self.refresh_hotkey_editor();
    }

    /// Captures a key press for the hotkey editor. Returns whether it was consumed.
    pub(super) fn on_window_event(&mut self, event: &WindowEvent) -> EventResult {
        if matches!(event, WindowEvent::Moved(_)) {
            self.on_window_moved();
        }
        let Editor::Hotkey {
            keys,
            capturing,
            modifiers,
            ..
        } = &mut self.editor
        else {
            return EventResult::Propagate;
        };
        let w = self.window.global::<HotkeyForm>();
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
                    w.set_capturing(false);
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
                        w.set_keys(keycaps(&hotkey.to_string()));
                        w.set_error("".into());
                        *keys = Some(hotkey);
                        *capturing = false;
                        w.set_capturing(false);
                    }
                    Err(e) => w.set_error(capitalize(&e.to_string()).into()),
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
            picks,
            ..
        } = &self.editor
        else {
            return;
        };
        let w = self.window.global::<HotkeyForm>();
        let Some(keys) = keys.clone() else {
            w.set_error("Click the key box and press a key combination first.".into());
            return;
        };
        let action = match picks.action() {
            Ok(action) => action,
            Err(e) => {
                w.set_error(e.into());
                return;
            }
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
            Err(e) => w.set_error(capitalize(&e).into()),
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
        let w = self.window.global::<HotkeyForm>();
        match self
            .request(|reply| Command::DeleteHotkey { keys, reply })
            .and_then(|r| r)
        {
            Ok(()) => self.close_editor(),
            Err(e) => w.set_error(capitalize(&e).into()),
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

/// The name of a display, with its ID when several have the same name.
fn display_label(all: &[DisplayInfo], display: &DisplayInfo) -> String {
    if all.iter().filter(|d| d.name == display.name).count() > 1 {
        format!("{} ({})", display.name, display.id)
    } else {
        display.name.clone()
    }
}
