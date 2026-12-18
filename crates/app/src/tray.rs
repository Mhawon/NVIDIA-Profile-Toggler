use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use npt_core::DEFAULT_PROFILE;
use npt_engine::service::Status;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// What a tray menu entry does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    Apply(String),
    Setup,
    Show,
    Quit,
}

/// What a menu is built from: active profile, (id, label) of each profile, default set.
type MenuKey = (Option<String>, Vec<(String, String)>, bool);

/// The notification-area icon. Dropping it removes the icon.
pub struct Tray {
    icon: TrayIcon,
    actions: Arc<Mutex<HashMap<MenuId, TrayAction>>>,
    /// What the current menu was built from, to rebuild it only when needed.
    shown: Option<MenuKey>,
}

impl Tray {
    /// `on_action` runs on the UI thread.
    pub fn new(on_action: impl Fn(TrayAction) + Send + Sync + 'static) -> Result<Self> {
        let icon = Icon::from_resource(1, None).context("loading tray icon from exe resources")?;
        let tray = TrayIconBuilder::new()
            .with_tooltip("Profile Toggler")
            .with_icon(icon)
            .build()
            .context("creating tray icon")?;

        let actions: Arc<Mutex<HashMap<MenuId, TrayAction>>> = Arc::default();
        let on_action = Arc::new(on_action);
        let menu_actions = actions.clone();
        let menu_handler = on_action.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let action = menu_actions
                .lock()
                .ok()
                .and_then(|a| a.get(&event.id).cloned());
            if let Some(action) = action {
                menu_handler(action);
            }
        })));
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                on_action(TrayAction::Show);
            }
        }));

        let mut tray = Self {
            icon: tray,
            actions,
            shown: None,
        };
        tray.update(&Status::default());
        Ok(tray)
    }

    /// Forces the next [`Tray::update`] to rebuild the menu (a click toggles check marks
    /// by itself, even when the active profile does not change).
    pub fn invalidate(&mut self) {
        self.shown = None;
    }

    /// Rebuilds the menu when the profiles or the active one changed.
    pub fn update(&mut self, status: &Status) {
        let key: MenuKey = (status.active.clone(), entries(status), status.has_default);
        if self.shown.as_ref() == Some(&key) {
            return;
        }
        let tooltip = if status.active_name.is_empty() {
            "Profile Toggler".to_owned()
        } else {
            format!("Profile Toggler: {}", status.active_name)
        };
        let _ = self.icon.set_tooltip(Some(tooltip));
        match self.build_menu(status) {
            Ok(menu) => {
                self.icon.set_menu(Some(Box::new(menu)));
                self.shown = Some(key);
            }
            Err(err) => tracing::warn!("cannot build the tray menu: {err}"),
        }
    }

    fn build_menu(&self, status: &Status) -> Result<Menu> {
        let menu = Menu::new();
        let mut actions = HashMap::new();
        let active = status.active.as_deref();

        for (id, label) in entries(status) {
            let enabled = id != DEFAULT_PROFILE || status.has_default;
            let item = CheckMenuItem::new(&label, enabled, active == Some(id.as_str()), None);
            actions.insert(item.id().clone(), TrayAction::Apply(id));
            menu.append(&item)?;
        }
        menu.append(&PredefinedMenuItem::separator())?;
        for (label, action) in [
            ("Open Profile Toggler", TrayAction::Show),
            ("Set up Default again", TrayAction::Setup),
        ] {
            let item = MenuItem::new(label, true, None);
            actions.insert(item.id().clone(), action);
            menu.append(&item)?;
        }
        menu.append(&PredefinedMenuItem::separator())?;
        let quit = MenuItem::new("Quit", true, None);
        actions.insert(quit.id().clone(), TrayAction::Quit);
        menu.append(&quit)?;

        *self.actions.lock().unwrap_or_else(|e| e.into_inner()) = actions;
        Ok(menu)
    }
}

/// (id, menu label) of Default and every profile, with its hotkey on the right.
fn entries(status: &Status) -> Vec<(String, String)> {
    std::iter::once((DEFAULT_PROFILE, "Default"))
        .chain(
            status
                .profiles
                .iter()
                .map(|p| (p.id.as_str(), p.name.as_str())),
        )
        .map(|(id, name)| {
            // "&" marks an access key in menus.
            let name = name.replace('&', "&&");
            let keys = crate::view::keys_for(id, &status.hotkeys);
            let label = if keys.is_empty() {
                name
            } else {
                format!("{name}\t{keys}")
            };
            (id.to_owned(), label)
        })
        .collect()
}
