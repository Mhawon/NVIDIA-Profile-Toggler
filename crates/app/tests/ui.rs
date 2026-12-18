//! Drives the real window with mouse and keyboard events, without a display.

slint::include_modules!();

use std::cell::RefCell;
use std::rc::Rc;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, Platform, PlatformError, PointerEventButton, WindowAdapter};
use slint::platform::{WindowEvent, update_timers_and_animations};
use slint::{LogicalPosition, ModelRc, PhysicalSize, Rgb8Pixel, SharedString, VecModel};

const WIDTH: u32 = 1040;
const HEIGHT: u32 = 668;

struct Headless(Rc<MinimalSoftwareWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

struct User {
    window: MainWindow,
    adapter: Rc<MinimalSoftwareWindow>,
}

impl User {
    /// Conditional elements only exist after a layout pass.
    fn settle(&self) {
        let mut pixels = vec![Rgb8Pixel::default(); (WIDTH * HEIGHT) as usize];
        for _ in 0..3 {
            update_timers_and_animations();
            self.adapter.request_redraw();
            self.adapter.draw_if_needed(|r| {
                r.render(&mut pixels, WIDTH as usize);
            });
        }
    }

    fn send(&self, event: WindowEvent) {
        self.window.window().dispatch_event(event);
    }

    fn drag(&self, from: (f32, f32), to: (f32, f32)) {
        self.settle();
        let button = PointerEventButton::Left;
        let at = |(x, y)| LogicalPosition::new(x, y);
        self.send(WindowEvent::PointerMoved { position: at(from) });
        self.send(WindowEvent::PointerPressed {
            position: at(from),
            button,
        });
        self.send(WindowEvent::PointerMoved { position: at(to) });
        self.send(WindowEvent::PointerReleased {
            position: at(to),
            button,
        });
        self.settle();
    }

    fn click(&self, x: f32, y: f32) {
        self.drag((x, y), (x, y));
    }

    fn press(&self, key: impl Into<SharedString>) {
        let text = key.into();
        self.send(WindowEvent::KeyPressed { text: text.clone() });
        self.send(WindowEvent::KeyReleased { text });
        self.settle();
    }
}

#[test]
fn window_reacts_to_mouse_and_keyboard() {
    let adapter = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(adapter.clone()))).unwrap();
    let window = MainWindow::new().unwrap();
    adapter.set_size(PhysicalSize::new(WIDTH, HEIGHT));
    window.show().unwrap();
    let user = User { window, adapter };
    let window = &user.window;
    user.send(WindowEvent::WindowActiveChanged(true));

    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let take = || std::mem::take(&mut *log.borrow_mut());
    let data = window.global::<AppData>();
    let card = |id: &str, active| ProfileCard {
        id: id.into(),
        name: id.into(),
        active,
        ..Default::default()
    };
    let profiles = |n: usize| {
        ModelRc::new(VecModel::from(
            (0..n)
                .map(|i| card(&format!("p{i}"), i == 0))
                .collect::<Vec<_>>(),
        ))
    };
    data.set_profiles(profiles(3));
    data.set_active_index(0);
    let l = log.clone();
    let actions = window.global::<Actions>();
    actions.on_apply(move |id| l.borrow_mut().push(format!("apply {id}")));
    let l = log.clone();
    actions.on_settings_changed(move || l.borrow_mut().push("settings".into()));
    let weak = window.as_weak();
    actions.on_go(move |page| weak.unwrap().global::<AppData>().set_page(page));

    // A picture applies its profile.
    user.click(300.0, 570.0);
    assert_eq!(take(), ["apply p1"]);

    // With many profiles, the wheel scrolls the strip.
    data.set_profiles(profiles(12));
    user.settle();
    user.send(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(300.0, 570.0),
        delta_x: 0.0,
        delta_y: -5000.0,
    });
    user.click(940.0, 570.0);
    assert_eq!(take(), ["apply p11"]);

    // Tabs with the mouse, then with the keyboard.
    user.click(212.0, 26.0);
    assert_eq!(data.get_page(), Page::Settings);
    // Tab stops: Profiles, Hotkeys…
    data.set_page(Page::Profiles);
    user.settle();
    user.press(Key::Tab);
    user.press(Key::Tab);
    user.press(Key::Return);
    assert_eq!(data.get_page(), Page::Hotkeys);

    // A switch changes its value, then reports it.
    data.set_page(Page::Settings);
    user.click(972.0, 127.0);
    assert!(data.get_start_with_windows());
    assert_eq!(take(), ["settings"]);

    // Sliders: drag, snap to the step, arrow keys, and no way out of the range.
    let form = window.global::<ProfileForm>();
    let l = log.clone();
    form.on_changed(move || l.borrow_mut().push("changed".into()));
    form.set_vibrance(50.0);
    form.set_gamma(1.0);
    data.set_page(Page::ProfileEditor);
    user.drag((870.0, 133.0), (1035.0, 133.0));
    assert_eq!(form.get_vibrance(), 100.0);
    assert!(!take().is_empty());
    user.click(870.0, 319.0);
    let steps = (form.get_gamma() - 0.4) / 0.05;
    assert!((steps - steps.round()).abs() < 1e-3, "{}", form.get_gamma());
    assert!(form.get_gamma() > 1.5);

    // Typing in the name, then Tab to the first slider.
    user.click(800.0, 65.0);
    user.press("H");
    user.press("i");
    assert_eq!(form.get_name(), "Hi");
    user.press(Key::Tab);
    user.press(Key::LeftArrow);
    assert_eq!(form.get_vibrance(), 99.0);

    // Choosing displays.
    form.set_all_displays(true);
    user.click(733.0, 439.0);
    assert!(!form.get_all_displays());
}
