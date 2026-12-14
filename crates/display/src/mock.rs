//! In-memory backend for tests and for running the engine without a GPU.

use std::collections::BTreeMap;

use npt_core::ColorSettings;

use crate::{ApplyOutcome, BackendError, Capabilities, ColorBackend, DisplayId};

#[derive(Debug, Default)]
pub struct MockBackend {
    displays: BTreeMap<String, (Capabilities, ColorSettings)>,
}

impl MockBackend {
    pub fn with_display(mut self, id: &str, caps: Capabilities) -> Self {
        self.displays
            .insert(id.to_owned(), (caps, ColorSettings::NEUTRAL));
        self
    }

    fn entry(
        &mut self,
        display: &DisplayId,
    ) -> Result<&mut (Capabilities, ColorSettings), BackendError> {
        self.displays
            .get_mut(&display.0)
            .ok_or_else(|| BackendError::UnknownDisplay(display.clone()))
    }
}

impl ColorBackend for MockBackend {
    fn displays(&self) -> Result<Vec<DisplayId>, BackendError> {
        Ok(self.displays.keys().cloned().map(DisplayId).collect())
    }

    fn capabilities(&self, display: &DisplayId) -> Result<Capabilities, BackendError> {
        self.displays
            .get(&display.0)
            .map(|(caps, _)| *caps)
            .ok_or_else(|| BackendError::UnknownDisplay(display.clone()))
    }

    fn read(&self, display: &DisplayId) -> Result<ColorSettings, BackendError> {
        self.displays
            .get(&display.0)
            .map(|(_, settings)| *settings)
            .ok_or_else(|| BackendError::UnknownDisplay(display.clone()))
    }

    fn apply(
        &mut self,
        display: &DisplayId,
        settings: &ColorSettings,
    ) -> Result<ApplyOutcome, BackendError> {
        let (caps, current) = self.entry(display)?;
        if !caps.vibrance && !caps.gamma_curve {
            return Ok(ApplyOutcome::Unsupported);
        }
        if caps.vibrance {
            current.vibrance = settings.vibrance;
        }
        if caps.gamma_curve {
            current.brightness = settings.brightness;
            current.contrast = settings.contrast;
            current.gamma = settings.gamma;
        }
        Ok(ApplyOutcome::Applied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: Capabilities = Capabilities {
        vibrance: true,
        gamma_curve: true,
    };
    const GAMMA_ONLY: Capabilities = Capabilities {
        vibrance: false,
        gamma_curve: true,
    };

    #[test]
    fn non_nvidia_display_keeps_its_vibrance() {
        let mut backend = MockBackend::default().with_display("igpu", GAMMA_ONLY);
        let id = DisplayId("igpu".into());
        let target = ColorSettings {
            vibrance: 90,
            gamma: 1.4,
            ..ColorSettings::NEUTRAL
        };

        assert_eq!(backend.apply(&id, &target).unwrap(), ApplyOutcome::Applied);
        let now = backend.read(&id).unwrap();
        assert_eq!(now.vibrance, ColorSettings::NEUTRAL.vibrance);
        assert_eq!(now.gamma, 1.4);
    }

    #[test]
    fn unknown_display_is_an_error() {
        let mut backend = MockBackend::default().with_display("a", FULL);
        let missing = DisplayId("b".into());
        assert!(matches!(
            backend.apply(&missing, &ColorSettings::NEUTRAL),
            Err(BackendError::UnknownDisplay(_))
        ));
    }
}
