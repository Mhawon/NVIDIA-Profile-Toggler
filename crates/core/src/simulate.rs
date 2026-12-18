//! Software simulation of display color adjustments for previews.

use crate::GammaRamp;

/// How a display alters colors: saturation first, then its gamma ramp.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub saturation: f32,
    pub ramp: GammaRamp,
}

impl Look {
    /// A display with no color adjustment.
    pub fn neutral() -> Self {
        Self {
            saturation: 1.0,
            ramp: GammaRamp::identity(),
        }
    }
}

/// Converts a driver's vibrance level into a saturation multiplier.
pub fn vibrance_saturation(level: i32, min: i32, default: i32) -> f32 {
    if default <= min {
        return 1.0;
    }

    ((level - min).max(0) as f32) / (default - min) as f32
}

/// Renders a BGRA GDI capture so that `screen` displays it as `target` would.
pub fn render(bgra: &[u8], target: &Look, screen: &Look) -> Vec<u8> {
    let tables = [
        ramp_compensation(&target.ramp.red, &screen.ramp.red),
        ramp_compensation(&target.ramp.green, &screen.ramp.green),
        ramp_compensation(&target.ramp.blue, &screen.ramp.blue),
    ];
    let inverse_screen_saturation = (screen.saturation >= 0.01).then_some(1.0 / screen.saturation);

    bgra.chunks_exact(4)
        .flat_map(|pixel| {
            let [red, green, blue] = saturate(
                [pixel[2] as f32, pixel[1] as f32, pixel[0] as f32],
                target.saturation,
            )
            .map(level);

            let compensated = [
                tables[0][usize::from(red)],
                tables[1][usize::from(green)],
                tables[2][usize::from(blue)],
            ];
            let [red, green, blue] = inverse_screen_saturation
                .map_or(compensated, |saturation| saturate(compensated, saturation))
                .map(level);

            [red, green, blue, 255]
        })
        .collect()
}

fn ramp_compensation(target: &[u16; 256], screen: &[u16; 256]) -> [f32; 256] {
    std::array::from_fn(|index| inverse_ramp(screen, target[index]))
}

fn inverse_ramp(ramp: &[u16; 256], value: u16) -> f32 {
    let upper = ramp.partition_point(|entry| *entry < value);
    match upper {
        0 => 0.0,
        256 => 255.0,
        index => {
            let low = ramp[index - 1];
            let high = ramp[index];
            // `low < value <= high`: never a division by zero.
            (index - 1) as f32 + (value - low) as f32 / (high - low) as f32
        }
    }
}

fn saturate([red, green, blue]: [f32; 3], saturation: f32) -> [f32; 3] {
    let luma = red * 0.2126 + green * 0.7152 + blue * 0.0722;
    [
        luma + (red - luma) * saturation,
        luma + (green - luma) * saturation,
        luma + (blue - luma) * saturation,
    ]
}

fn level(channel: f32) -> u8 {
    channel.clamp(0.0, 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ColorSettings;

    fn gamma_look(gamma: f32, saturation: f32) -> Look {
        Look {
            saturation,
            ramp: GammaRamp::from_settings(&ColorSettings {
                gamma,
                ..ColorSettings::NEUTRAL
            }),
        }
    }

    #[test]
    fn neutral_looks_preserve_pixels_with_bgr_to_rgb_swap() {
        let pixels = [10, 20, 30, 0, 40, 50, 60, 0];
        assert_eq!(
            render(&pixels, &Look::neutral(), &Look::neutral()),
            vec![30, 20, 10, 255, 60, 50, 40, 255]
        );
    }

    #[test]
    fn matching_target_and_screen_restore_mid_tones() {
        let look = gamma_look(1.5, 1.3);
        let pixels = [48, 96, 144, 0, 128, 160, 192, 0];

        let rendered = render(&pixels, &look, &look);
        for (input, output) in pixels.chunks_exact(4).zip(rendered.chunks_exact(4)) {
            for (expected, actual) in [input[2], input[1], input[0]]
                .into_iter()
                .zip(output[..3].iter().copied())
            {
                assert!(expected.abs_diff(actual) <= 2);
            }
        }
    }

    #[test]
    fn zero_saturation_is_gray() {
        let target = Look {
            saturation: 0.0,
            ramp: GammaRamp::identity(),
        };
        let rendered = render(&[20, 100, 240, 0], &target, &Look::neutral());

        assert_eq!(rendered[0], rendered[1]);
        assert_eq!(rendered[1], rendered[2]);
    }

    #[test]
    fn neutral_screen_applies_target_ramp_directly() {
        let target = gamma_look(1.5, 1.0);
        let rendered = render(&[64, 128, 192, 0], &target, &Look::neutral());

        assert_eq!(
            rendered,
            vec![
                (target.ramp.red[192] as f32 / 257.0).round() as u8,
                (target.ramp.green[128] as f32 / 257.0).round() as u8,
                (target.ramp.blue[64] as f32 / 257.0).round() as u8,
                255,
            ]
        );
    }

    #[test]
    fn vibrance_saturation_scales_from_the_minimum() {
        assert_eq!(vibrance_saturation(0, 0, 50), 0.0);
        assert_eq!(vibrance_saturation(50, 0, 50), 1.0);
        assert_eq!(vibrance_saturation(100, 0, 50), 2.0);
        assert_eq!(vibrance_saturation(-10, 0, 50), 0.0);
        assert_eq!(vibrance_saturation(25, 50, 50), 1.0);
    }
}
