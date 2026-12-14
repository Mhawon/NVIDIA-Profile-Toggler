use serde::{Deserialize, Serialize};

/// The color adjustments a profile applies to a display.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColorSettings {
    /// NVIDIA digital vibrance as the driver's raw level, clamped to the range the driver
    /// reports (0-100 with default 50 on current GPUs, like the NVIDIA Control Panel).
    pub vibrance: u8,
    /// 0.0-1.0, 0.5 is neutral.
    pub brightness: f32,
    /// 0.0-1.0, 0.5 is neutral.
    pub contrast: f32,
    /// 0.4-2.8, 1.0 is neutral.
    pub gamma: f32,
}

impl ColorSettings {
    pub const VIBRANCE_RANGE: (u8, u8) = (0, 100);
    pub const BRIGHTNESS_RANGE: (f32, f32) = (0.0, 1.0);
    pub const CONTRAST_RANGE: (f32, f32) = (0.0, 1.0);
    pub const GAMMA_RANGE: (f32, f32) = (0.4, 2.8);

    /// Neutral settings: no visible change on a display at driver defaults.
    pub const NEUTRAL: Self = Self {
        vibrance: 50,
        brightness: 0.5,
        contrast: 0.5,
        gamma: 1.0,
    };

    pub fn validate(&self) -> Result<(), ValidationError> {
        check_range(
            "vibrance",
            f32::from(self.vibrance),
            range_f32(Self::VIBRANCE_RANGE),
        )?;
        check_range("brightness", self.brightness, Self::BRIGHTNESS_RANGE)?;
        check_range("contrast", self.contrast, Self::CONTRAST_RANGE)?;
        check_range("gamma", self.gamma, Self::GAMMA_RANGE)?;
        Ok(())
    }
}

impl Default for ColorSettings {
    fn default() -> Self {
        Self::NEUTRAL
    }
}

/// A named set of color adjustments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    /// Stable identifier, referenced by hotkeys.
    pub id: String,
    pub name: String,
    #[serde(flatten)]
    pub color: ColorSettings,
    #[serde(default)]
    pub displays: Displays,
}

/// Which displays a profile applies to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Displays {
    #[default]
    All,
    /// Display IDs. Displays that are not connected are skipped.
    Only(Vec<String>),
}

impl Displays {
    pub fn includes(&self, display_id: &str) -> bool {
        match self {
            Self::All => true,
            Self::Only(ids) => ids.iter().any(|id| id == display_id),
        }
    }
}

impl Serialize for Displays {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::All => s.serialize_str("all"),
            Self::Only(ids) => ids.serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for Displays {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Text(String),
            List(Vec<String>),
        }
        match Repr::deserialize(d)? {
            Repr::Text(t) if t == "all" => Ok(Self::All),
            Repr::Text(t) => Err(serde::de::Error::custom(format!(
                "displays must be \"all\" or a list of display IDs, got \"{t}\""
            ))),
            Repr::List(ids) => Ok(Self::Only(ids)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ValidationError {
    #[error("{field} = {value} is outside the allowed range {min}..={max}")]
    OutOfRange {
        field: &'static str,
        value: f32,
        min: f32,
        max: f32,
    },
}

fn range_f32((min, max): (u8, u8)) -> (f32, f32) {
    (f32::from(min), f32::from(max))
}

fn check_range(
    field: &'static str,
    value: f32,
    (min, max): (f32, f32),
) -> Result<(), ValidationError> {
    if value.is_finite() && (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(ValidationError::OutOfRange {
            field,
            value,
            min,
            max,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_is_valid() {
        assert_eq!(ColorSettings::NEUTRAL.validate(), Ok(()));
    }

    #[test]
    fn rejects_out_of_range_and_nan() {
        let too_bright = ColorSettings {
            brightness: 1.5,
            ..ColorSettings::NEUTRAL
        };
        assert!(too_bright.validate().is_err());
        let nan_gamma = ColorSettings {
            gamma: f32::NAN,
            ..ColorSettings::NEUTRAL
        };
        assert!(nan_gamma.validate().is_err());
    }

    #[test]
    fn legacy_tarkov_profile_is_valid() {
        // Values taken from the legacy C# app's config.json.
        let tarkov = ColorSettings {
            vibrance: 90,
            brightness: 0.55,
            contrast: 0.7,
            gamma: 2.8,
        };
        assert_eq!(tarkov.validate(), Ok(()));
    }
}
