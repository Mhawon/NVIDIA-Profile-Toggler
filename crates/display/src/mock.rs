//! In-memory backend for tests and for running the engine without a GPU.

use std::collections::BTreeMap;

use npt_core::GammaRamp;

use crate::{BackendError, ColorBackend, ColorMode, DisplayId, DisplayInfo, VibranceRange};

const NVIDIA_RANGE: VibranceRange = VibranceRange {
    min: 0,
    max: 100,
    default: 50,
};

#[derive(Debug)]
struct MockDisplay {
    info: DisplayInfo,
    vibrance: i32,
    ramp: GammaRamp,
}

/// Simulated displays. By default every write is accepted.
#[derive(Debug, Default)]
pub struct MockBackend {
    displays: BTreeMap<DisplayId, MockDisplay>,
    /// Like Windows: refuse ramps farther than this from identity.
    max_ramp_distance: Option<u16>,
    /// Accept ramp writes but keep the old ramp.
    ignore_ramps: bool,
    writes: usize,
}

impl MockBackend {
    pub fn with_nvidia_display(self, id: &str) -> Self {
        self.with_display(id, Some(NVIDIA_RANGE))
    }

    pub fn with_other_display(self, id: &str) -> Self {
        self.with_display(id, None)
    }

    fn with_display(mut self, id: &str, vibrance: Option<VibranceRange>) -> Self {
        let id = DisplayId(id.to_owned());
        let info = DisplayInfo {
            id: id.clone(),
            name: format!("Mock {id}"),
            gdi_name: format!("\\\\.\\DISPLAY{}", self.displays.len() + 1),
            adapter: if vibrance.is_some() {
                "Mock NVIDIA GPU"
            } else {
                "Mock GPU"
            }
            .into(),
            primary: self.displays.is_empty(),
            color_mode: ColorMode::Sdr,
            vibrance,
            gamma_ramp: true,
            notes: Vec::new(),
        };
        let vibrance = vibrance.map_or(0, |r| r.default);
        self.displays.insert(
            id,
            MockDisplay {
                info,
                vibrance,
                ramp: GammaRamp::identity(),
            },
        );
        self
    }

    pub fn rejecting_ramps_beyond(mut self, distance: u16) -> Self {
        self.max_ramp_distance = Some(distance);
        self
    }

    pub fn silently_ignoring_ramps(mut self) -> Self {
        self.ignore_ramps = true;
        self
    }

    /// Number of successful write calls so far.
    pub fn writes(&self) -> usize {
        self.writes
    }

    fn get(&mut self, id: &DisplayId) -> Result<&mut MockDisplay, BackendError> {
        self.displays
            .get_mut(id)
            .ok_or_else(|| BackendError::UnknownDisplay(id.clone()))
    }
}

impl ColorBackend for MockBackend {
    fn displays(&mut self) -> Result<Vec<DisplayInfo>, BackendError> {
        Ok(self.displays.values().map(|d| d.info.clone()).collect())
    }

    fn read_vibrance(&mut self, id: &DisplayId) -> Result<i32, BackendError> {
        let display = self.get(id)?;
        match display.info.vibrance {
            Some(_) => Ok(display.vibrance),
            None => Err(BackendError::Unsupported("no NVIDIA GPU".into())),
        }
    }

    fn write_vibrance(&mut self, id: &DisplayId, level: i32) -> Result<(), BackendError> {
        let display = self.get(id)?;
        let range = display
            .info
            .vibrance
            .ok_or_else(|| BackendError::Unsupported("no NVIDIA GPU".into()))?;
        display.vibrance = range.clamp(level);
        self.writes += 1;
        Ok(())
    }

    fn read_ramp(&mut self, id: &DisplayId) -> Result<GammaRamp, BackendError> {
        Ok(self.get(id)?.ramp.clone())
    }

    fn write_ramp(&mut self, id: &DisplayId, ramp: &GammaRamp) -> Result<(), BackendError> {
        if let Some(max) = self.max_ramp_distance
            && ramp.distance_from_identity() > max
        {
            return Err(BackendError::Rejected(
                "SetDeviceGammaRamp returned FALSE".into(),
            ));
        }
        let ignore = self.ignore_ramps;
        let display = self.get(id)?;
        if !ignore {
            display.ramp = ramp.clone();
        }
        self.writes += 1;
        Ok(())
    }
}
