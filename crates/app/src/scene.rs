//! The sample scene, and what each profile does to it.
//!
//! A profile is easier to recognize as a picture than as four numbers, so the window shows
//! the same scene through every profile. Like the editor's preview, the pictures are
//! computed for the display they are shown on, which already applies the active profile.

use npt_core::simulate::{self, Look, vibrance_saturation};
use npt_core::{Baseline, ColorSettings, Displays, GammaRamp};
use npt_display::{ColorMode, DisplayInfo};
use slint::{Image, SharedPixelBuffer};

static SCENE: &[u8] = include_bytes!("../../../assets/scene.jpg");

/// Sharp enough for small pictures on high-DPI screens.
const THUMB_WIDTH: u32 = 400;
const FULL_WIDTH: u32 = 1280;

/// BGRA pixels, like a GDI capture.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Picture {
    /// The sample scene, `width` pixels wide.
    pub fn scene(width: u32) -> Self {
        let scene = image::load_from_memory_with_format(SCENE, image::ImageFormat::Jpeg)
            .expect("the embedded scene is a valid JPEG");
        let height = width * scene.height() / scene.width();
        let scene = if width == scene.width() {
            scene
        } else {
            scene.resize_exact(width, height, image::imageops::FilterType::Triangle)
        };
        let mut bgra = scene.into_rgba8().into_raw();
        for pixel in bgra.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Self {
            width,
            height,
            bgra,
        }
    }
}

/// What `display` does to colors with this vibrance level and ramp.
pub fn look(display: &DisplayInfo, vibrance: Option<i32>, ramp: Option<GammaRamp>) -> Look {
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

/// What a profile looks like on `display`, or on a fully capable one.
pub fn profile_look(display: Option<&DisplayInfo>, color: &ColorSettings) -> Look {
    let ramp = GammaRamp::from_settings(color);
    match display {
        Some(display) => look(display, Some(color.vibrance.into()), Some(ramp)),
        None => Look {
            saturation: vibrance_saturation(color.vibrance.into(), 0, 50),
            ramp,
        },
    }
}

/// What the validated Default looks like on `display`.
pub fn default_look(display: Option<&DisplayInfo>, baseline: Option<&Baseline>) -> Look {
    display
        .and_then(|d| Some((d, baseline?.displays.get(&d.id.0)?)))
        .map_or_else(Look::neutral, |(display, saved)| {
            look(
                display,
                saved.vibrance,
                saved.ramp.as_ref().map(|r| r.to_ramp()),
            )
        })
}

/// The display that best represents `targets`: the primary one if included.
pub fn representative<'a>(
    displays: &'a [DisplayInfo],
    targets: &Displays,
) -> Option<&'a DisplayInfo> {
    displays
        .iter()
        .filter(|d| targets.includes(&d.id.0))
        .max_by_key(|d| d.primary)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Thumb,
    Full,
}

struct Rendered {
    size: Size,
    target: Look,
    screen: Look,
    image: Image,
    used: bool,
}

/// Renders the scene through profiles, keeping the pictures that are still shown.
pub struct Gallery {
    thumb: Picture,
    full: Picture,
    rendered: Vec<Rendered>,
}

impl Gallery {
    pub fn new() -> Self {
        Self {
            thumb: Picture::scene(THUMB_WIDTH),
            full: Picture::scene(FULL_WIDTH),
            rendered: Vec::new(),
        }
    }

    /// The scene so that `screen`, showing it, makes it look like `target`.
    pub fn picture(&mut self, size: Size, target: &Look, screen: &Look) -> Image {
        if let Some(known) = self
            .rendered
            .iter_mut()
            .find(|r| r.size == size && r.target == *target && r.screen == *screen)
        {
            known.used = true;
            return known.image.clone();
        }
        let source = match size {
            Size::Thumb => &self.thumb,
            Size::Full => &self.full,
        };
        let image = to_image(
            &simulate::render(&source.bgra, target, screen),
            source.width,
            source.height,
        );
        self.rendered.push(Rendered {
            size,
            target: target.clone(),
            screen: screen.clone(),
            image: image.clone(),
            used: true,
        });
        image
    }

    /// Forgets the pictures that were not asked for since the last call.
    pub fn tidy(&mut self) {
        self.rendered.retain(|r| r.used);
        for r in &mut self.rendered {
            r.used = false;
        }
    }
}

pub fn to_image(rgba: &[u8], width: u32, height: u32) -> Image {
    Image::from_rgba8(SharedPixelBuffer::clone_from_slice(rgba, width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_has_the_requested_size() {
        let p = Picture::scene(160);
        assert_eq!((p.width, p.height), (160, 90));
        assert_eq!(p.bgra.len(), 160 * 90 * 4);
    }

    #[test]
    fn gallery_keeps_only_what_is_used() {
        let mut gallery = Gallery::new();
        let neutral = Look::neutral();
        let vivid = Look {
            saturation: 1.5,
            ..Look::neutral()
        };
        gallery.picture(Size::Thumb, &neutral, &neutral);
        gallery.picture(Size::Thumb, &vivid, &neutral);
        gallery.tidy();
        gallery.picture(Size::Thumb, &vivid, &neutral);
        assert_eq!(gallery.rendered.len(), 2);
        gallery.tidy();
        assert_eq!(gallery.rendered.len(), 1);
    }
}
