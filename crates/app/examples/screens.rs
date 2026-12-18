//! Renders every page of the window to PNG files, with made-up data, on any platform:
//!
//! ```sh
//! cargo run -p nvidia-profile-toggler --example screens -- <folder> [width height scale]
//! ```

#[allow(dead_code)]
#[path = "../src/scene.rs"]
mod scene;
#[allow(dead_code)]
#[path = "../src/view.rs"]
mod view;

slint::include_modules!();

use std::path::Path;
use std::rc::Rc;

use npt_core::{Action, Baseline, ColorSettings, Displays, Hotkey, HotkeyBinding};
use npt_display::{ColorMode, DisplayId, DisplayInfo, VibranceRange};
use npt_engine::DisplaySnapshot;
use npt_engine::service::{HotkeyStatus, ProfileStatus, Status, describe, summary};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, WindowAdapter, WindowEvent};
use slint::{ModelRc, PhysicalSize, Rgb8Pixel, VecModel};

struct Headless(Rc<MinimalSoftwareWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

struct Camera {
    adapter: Rc<MinimalSoftwareWindow>,
    size: PhysicalSize,
    folder: String,
}

impl Camera {
    fn shoot(&self, name: &str) {
        // Conditional elements and layouts settle over a few passes.
        let (w, h) = (self.size.width, self.size.height);
        let mut pixels = vec![Rgb8Pixel::default(); (w * h) as usize];
        for _ in 0..3 {
            slint::platform::update_timers_and_animations();
            self.adapter.request_redraw();
            self.adapter.draw_if_needed(|renderer| {
                renderer.render(&mut pixels, w as usize);
            });
        }
        let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
        let path = Path::new(&self.folder).join(format!("{name}.png"));
        image::save_buffer(&path, &bytes, w, h, image::ExtendedColorType::Rgb8)
            .expect("cannot write the picture");
        println!("{}", path.display());
    }
}

fn display(id: &str, name: &str, nvidia: bool, primary: bool) -> DisplayInfo {
    DisplayInfo {
        id: DisplayId(id.into()),
        name: name.into(),
        gdi_name: format!(r"\\.\DISPLAY{}", if primary { 1 } else { 2 }),
        adapter: "GPU".into(),
        primary,
        color_mode: ColorMode::Sdr,
        vibrance: nvidia.then_some(VibranceRange {
            min: 0,
            max: 100,
            default: 50,
        }),
        gamma_ramp: true,
        notes: if nvidia {
            vec![]
        } else {
            vec!["not driven by an NVIDIA GPU: no digital vibrance".into()]
        },
    }
}

fn status() -> Status {
    let profile = |id: &str, name: &str, vibrance, brightness, contrast, gamma| {
        let color = ColorSettings {
            vibrance,
            brightness,
            contrast,
            gamma,
        };
        ProfileStatus {
            id: id.into(),
            name: name.into(),
            summary: summary(&color),
            color,
            displays: Displays::Only(vec!["a".into()]),
        }
    };
    let profiles = vec![
        profile("tarkov", "Tarkov", 80, 0.5, 0.6, 1.7),
        profile("night", "Tarkov night", 62, 0.55, 0.6, 2.5),
        profile("shooter", "Shooter", 95, 0.5, 0.6, 1.15),
        profile("movies", "Movies", 58, 0.47, 0.56, 0.9),
    ];
    let name_of = |id: &str| {
        profiles
            .iter()
            .find(|p| p.id == id)
            .map_or("Default".to_owned(), |p| p.name.clone())
    };
    let hotkey = |keys: &str, action: Action, error: Option<&str>| HotkeyStatus {
        binding: HotkeyBinding {
            keys: keys.parse::<Hotkey>().expect("valid keys"),
            action: action.clone(),
        },
        keys: keys.into(),
        action: describe(&action, &name_of),
        error: error.map(str::to_owned),
        pending: false,
    };
    let hotkeys = vec![
        hotkey("Ctrl+F1", Action::Switch("default".into()), None),
        hotkey(
            "Ctrl+F3",
            Action::Toggle(["default".into(), "tarkov".into()]),
            None,
        ),
        hotkey(
            "Ctrl+F4",
            Action::Toggle(["tarkov".into(), "night".into()]),
            None,
        ),
        hotkey(
            "Ctrl+F5",
            Action::Switch("shooter".into()),
            Some("already used by another app"),
        ),
        hotkey(
            "Ctrl+Shift+F6",
            Action::Cycle(profiles.iter().map(|p| p.id.clone()).collect()),
            None,
        ),
        hotkey("Ctrl+Alt+F12", Action::Reset, None),
    ];
    Status {
        active: Some("tarkov".into()),
        active_name: "Tarkov".into(),
        hotkeys,
        displays: vec![
            display("a", "Odyssey G7", true, true),
            display("b", "DELL U2419H", false, false),
        ],
        has_default: true,
        baseline: Some(Baseline {
            validated_at: 1_797_206_400,
            ..Default::default()
        }),
        profiles,
        ..Default::default()
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |i: usize, default: f32| {
        args.get(i).map_or(default, |a| {
            a.parse().expect("width, height and scale are numbers")
        })
    };
    let folder = args.first().cloned().unwrap_or_else(|| ".".into());
    std::fs::create_dir_all(&folder).expect("cannot create the folder");
    let (width, height, scale) = (number(1, 1040.0), number(2, 668.0), number(3, 1.0));

    let adapter = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(adapter.clone()))).expect("first platform");
    let window = MainWindow::new().expect("window");
    let size = PhysicalSize::new((width * scale) as u32, (height * scale) as u32);
    window
        .window()
        .dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: scale,
        });
    adapter.set_size(size);
    window.show().expect("show");
    let camera = Camera {
        adapter,
        size,
        folder,
    };

    let data = window.global::<AppData>();
    data.set_version(env!("CARGO_PKG_VERSION").into());
    let mut gallery = scene::Gallery::new();
    // As if the window was on the second display, where Default is active: the pictures then
    // look in the files like they do on a real screen.
    let mut show = |status: &Status| {
        view::show(&window, status, &mut gallery, Some(r"\\.\DISPLAY2"));
    };

    let full = status();
    let start = std::time::Instant::now();
    show(&full);
    println!("pictures rendered in {:?}", start.elapsed());
    camera.shoot("profiles");

    let mut many = full.clone();
    for i in 0..4 {
        let mut p = many.profiles[i].clone();
        p.id = format!("{}-2", p.id);
        p.name = format!("{} with a very long name", p.name);
        many.profiles.push(p);
    }
    many.active = Some("tarkov-2".into());
    many.message = Some("The last session did not end cleanly: Default was restored.".into());
    many.problems = vec!["hotkey Ctrl+F9: unknown profile \"cs2\"".into()];
    show(&many);
    camera.shoot("profiles-many");

    show(&Status {
        active: Some("default".into()),
        active_name: "Default".into(),
        profiles: vec![],
        hotkeys: vec![],
        ..full.clone()
    });
    camera.shoot("profiles-empty");
    data.set_page(Page::Hotkeys);
    camera.shoot("hotkeys-empty");

    show(&full);
    camera.shoot("hotkeys");
    let form = window.global::<HotkeyForm>();
    let mut picks = view::Picks::from_action(&full.hotkeys[1].binding.action);
    view::show_picks(&window, &picks);
    form.set_keys(view::keycaps("Ctrl+F3"));
    form.set_row(1);
    form.set_open(true);
    camera.shoot("hotkeys-edit");
    form.set_row(-1);
    form.set_capturing(true);
    picks.kind = view::ActionKind::Cycle;
    picks.pick("movies");
    view::show_picks(&window, &picks);
    form.set_error("This combination is already used by another hotkey.".into());
    camera.shoot("hotkeys-new");

    data.set_page(Page::Settings);
    camera.shoot("settings");

    let color = full.profiles[0].color;
    let form = window.global::<ProfileForm>();
    let neutral = npt_core::simulate::Look::neutral();
    form.set_name("Tarkov".into());
    form.set_vibrance(color.vibrance.into());
    form.set_brightness(color.brightness * 100.0);
    form.set_contrast(color.contrast * 100.0);
    form.set_gamma(color.gamma);
    form.set_curve(view::curve_path(&color).into());
    form.set_effect(view::effect(&color).into());
    form.set_note(
        "Simulated for Odyssey G7. Your real screen does not change while you edit.".into(),
    );
    form.set_displays(ModelRc::new(VecModel::from(vec![
        DisplayChoice {
            id: "a".into(),
            name: "Odyssey G7".into(),
            checked: true,
        },
        DisplayChoice {
            id: "b".into(),
            name: "DELL U2419H".into(),
            checked: false,
        },
    ])));
    let mut pictures = scene::Gallery::new();
    form.set_picture(pictures.picture(
        scene::Size::Full,
        &scene::profile_look(None, &color),
        &neutral,
    ));
    form.set_default_picture(pictures.picture(scene::Size::Full, &neutral, &neutral));
    data.set_page(Page::ProfileEditor);
    camera.shoot("editor");
    form.set_live(true);
    form.set_error("Another profile has this name.".into());
    camera.shoot("editor-live");

    let setup = full
        .displays
        .iter()
        .map(|info| DisplaySnapshot {
            vibrance: info.vibrance.map(|r| r.default),
            ramp: Some(npt_core::GammaRamp::identity()),
            info: info.clone(),
        })
        .collect();
    show(&Status {
        setup: Some(setup),
        ..full.clone()
    });
    camera.shoot("setup");
    show(&Status {
        fatal: Some("No display could be read.".into()),
        ..full
    });
    camera.shoot("fatal");
}
