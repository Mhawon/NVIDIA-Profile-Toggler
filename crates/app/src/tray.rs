use std::sync::Arc;

use anyhow::{Context, Result};
use slint::ComponentHandle;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::MainWindow;

/// The notification-area icon. Dropping it removes the icon.
pub struct Tray {
    _icon: TrayIcon,
}

impl Tray {
    pub fn new(window: slint::Weak<MainWindow>) -> Result<Self> {
        let show = MenuItem::new("Show", true, None);
        let quit = MenuItem::new("Quit", true, None);
        let menu = Menu::new();
        menu.append_items(&[&show, &PredefinedMenuItem::separator(), &quit])?;

        let icon = Icon::from_resource(1, None).context("loading tray icon from exe resources")?;
        let tray = TrayIconBuilder::new()
            .with_tooltip("NVIDIA Profile Toggler")
            .with_icon(icon)
            .with_menu(Box::new(menu))
            .build()
            .context("creating tray icon")?;

        let (show_id, quit_id) = (show.id().clone(), quit.id().clone());
        let menu_window = window.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if event.id == quit_id {
                let _ = slint::quit_event_loop();
            } else if event.id == show_id {
                show_window(&menu_window);
            }
        })));

        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(&window);
            }
        }));

        Ok(Self { _icon: tray })
    }
}

/// Tray callbacks may run outside the Slint event loop: hop back onto it.
fn show_window(window: &slint::Weak<MainWindow>) {
    let _ = window.upgrade_in_event_loop(|w| {
        let _ = w.show();
    });
}
