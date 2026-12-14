//! "Default": the display state the user validated during setup.
//!
//! Stored as raw values (vibrance level and the full gamma ramp) because the
//! validated state may come from a calibration tool or the NVIDIA Control Panel and
//! does not have to match our brightness/contrast/gamma formula.

use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::GammaRamp;
use crate::curve::RAMP_SIZE;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Baseline {
    pub version: u32,
    /// When the user validated it, in seconds since the Unix epoch.
    #[serde(default)]
    pub validated_at: u64,
    /// Keyed by display ID.
    #[serde(default)]
    pub displays: BTreeMap<String, DisplayBaseline>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayBaseline {
    /// Monitor name when validated, to show the user what this entry is.
    pub name: String,
    /// Raw digital vibrance level; absent when the display has no vibrance control.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vibrance: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp: Option<StoredRamp>,
}

/// A gamma ramp in a config file: `"linear"` or base64 of the 1536-byte table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredRamp {
    Linear,
    Custom(Box<GammaRamp>),
}

impl StoredRamp {
    pub fn from_ramp(ramp: &GammaRamp) -> Self {
        if *ramp == GammaRamp::identity() {
            Self::Linear
        } else {
            Self::Custom(Box::new(ramp.clone()))
        }
    }

    pub fn to_ramp(&self) -> GammaRamp {
        match self {
            Self::Linear => GammaRamp::identity(),
            Self::Custom(r) => (**r).clone(),
        }
    }
}

impl Serialize for StoredRamp {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Linear => s.serialize_str("linear"),
            Self::Custom(ramp) => {
                let bytes: Vec<u8> = ramp
                    .channels()
                    .iter()
                    .flat_map(|c| c.iter())
                    .flat_map(|v| v.to_le_bytes())
                    .collect();
                s.serialize_str(&STANDARD.encode(bytes))
            }
        }
    }
}

impl<'de> Deserialize<'de> for StoredRamp {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let text = String::deserialize(d)?;
        if text == "linear" {
            return Ok(Self::Linear);
        }
        let bytes = STANDARD.decode(text.as_bytes()).map_err(D::Error::custom)?;
        if bytes.len() != RAMP_SIZE * 3 * 2 {
            return Err(D::Error::custom(format!(
                "gamma ramp must be {} bytes, got {}",
                RAMP_SIZE * 6,
                bytes.len()
            )));
        }
        let mut values = bytes
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]));
        let mut channel = || std::array::from_fn(|_| values.next().unwrap_or_default());
        let (red, green, blue) = (channel(), channel(), channel());
        Ok(Self::Custom(Box::new(GammaRamp { red, green, blue })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ColorSettings;

    #[test]
    fn round_trips_through_toml() {
        let custom = GammaRamp::from_settings(&ColorSettings {
            gamma: 1.7,
            ..ColorSettings::NEUTRAL
        });
        let mut baseline = Baseline {
            version: 1,
            ..Default::default()
        };
        baseline.displays.insert(
            "ACR0604-0461D9BA".into(),
            DisplayBaseline {
                name: "Acer".into(),
                vibrance: Some(90),
                ramp: Some(StoredRamp::Linear),
            },
        );
        baseline.displays.insert(
            "LHCFFFF".into(),
            DisplayBaseline {
                name: "PGN340".into(),
                vibrance: None,
                ramp: Some(StoredRamp::from_ramp(&custom)),
            },
        );

        let text = toml::to_string(&baseline).unwrap();
        assert!(text.contains("ramp = \"linear\""));
        let back: Baseline = toml::from_str(&text).unwrap();
        assert_eq!(back, baseline);
        assert_eq!(
            back.displays["LHCFFFF"].ramp.as_ref().unwrap().to_ramp(),
            custom
        );
    }

    #[test]
    fn rejects_truncated_ramp() {
        let err = toml::from_str::<DisplayBaseline>("name = \"x\"\nramp = \"AAAA\"").unwrap_err();
        assert!(err.to_string().contains("1536 bytes"));
    }
}
