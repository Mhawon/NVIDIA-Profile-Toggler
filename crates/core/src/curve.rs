//! Gamma ramp computation.
//!
//! The formula reproduces `WindowsDisplayAPI.DisplayGammaRamp(brightness, contrast, gamma)`,
//! which the legacy C# app used, so imported profiles look exactly the same.
//! `tests/legacy_parity.rs` checks it against ramps produced by the original DLL.

use crate::ColorSettings;

/// Number of entries per channel in a Windows gamma ramp.
pub const RAMP_SIZE: usize = 256;

/// A 3 × 256 gamma ramp, laid out like the Win32 `SetDeviceGammaRamp` buffer.
#[derive(Clone, PartialEq, Eq)]
#[repr(C)]
pub struct GammaRamp {
    pub red: [u16; RAMP_SIZE],
    pub green: [u16; RAMP_SIZE],
    pub blue: [u16; RAMP_SIZE],
}

impl GammaRamp {
    /// The linear ramp: no adjustment.
    pub fn identity() -> Self {
        let channel = std::array::from_fn(|i| (i * 257) as u16);
        Self::uniform(channel)
    }

    /// Same curve on all three channels.
    pub fn uniform(channel: [u16; RAMP_SIZE]) -> Self {
        Self {
            red: channel,
            green: channel,
            blue: channel,
        }
    }

    /// Ramp for the brightness, contrast and gamma of `settings` (vibrance is not part of it).
    pub fn from_settings(settings: &ColorSettings) -> Self {
        Self::uniform(legacy_channel(
            f64::from(settings.brightness),
            f64::from(settings.contrast),
            f64::from(settings.gamma),
        ))
    }

    /// Largest absolute difference between two ramps, over all channels and entries.
    pub fn max_deviation(&self, other: &Self) -> u16 {
        self.channels()
            .iter()
            .zip(other.channels())
            .flat_map(|(a, b)| a.iter().zip(b.iter()))
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0)
    }

    /// Largest distance of any entry from the identity ramp.
    pub fn distance_from_identity(&self) -> u16 {
        self.max_deviation(&Self::identity())
    }

    pub fn channels(&self) -> [&[u16; RAMP_SIZE]; 3] {
        [&self.red, &self.green, &self.blue]
    }
}

impl std::fmt::Debug for GammaRamp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sample = |c: &[u16; RAMP_SIZE]| [c[0], c[64], c[128], c[192], c[255]];
        f.debug_struct("GammaRamp")
            .field("red", &sample(&self.red))
            .field("green", &sample(&self.green))
            .field("blue", &sample(&self.blue))
            .finish()
    }
}

/// One channel of the legacy WindowsDisplayAPI curve.
pub fn legacy_channel(brightness: f64, contrast: f64, gamma: f64) -> [u16; RAMP_SIZE] {
    let gamma = gamma.clamp(0.4, 2.8);
    let contrast = (contrast.clamp(0.0, 1.0) - 0.5) * 2.0;
    let brightness = (brightness.clamp(0.0, 1.0) - 0.5) * 2.0;

    let mut offset = if contrast > 0.0 {
        contrast * -25.4
    } else {
        contrast * -32.0
    };
    let range = 255.0 + offset * 2.0;
    offset += brightness * (range / 5.0);

    std::array::from_fn(|i| {
        let x = ((i as f64 + offset) / range)
            .powf(1.0 / gamma)
            .clamp(0.0, 1.0);
        // .NET's Math.Round rounds half to even.
        (x * 65535.0).round_ties_even() as u16
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_settings_give_identity() {
        assert_eq!(
            GammaRamp::from_settings(&ColorSettings::NEUTRAL),
            GammaRamp::identity()
        );
    }

    #[test]
    fn deviation_is_symmetric() {
        let a = GammaRamp::identity();
        let b = GammaRamp::from_settings(&ColorSettings {
            gamma: 2.0,
            ..ColorSettings::NEUTRAL
        });
        assert_eq!(a.max_deviation(&b), b.max_deviation(&a));
        assert!(a.max_deviation(&b) > 0);
    }

    #[test]
    fn ramp_is_monotonic() {
        let ramp = GammaRamp::from_settings(&ColorSettings {
            vibrance: 50,
            brightness: 0.8,
            contrast: 0.3,
            gamma: 2.8,
        });
        assert!(ramp.red.windows(2).all(|w| w[0] <= w[1]));
    }
}
