//! The real backend: DisplayConfig for enumeration, GDI gamma ramps, NVAPI for vibrance.

pub mod capture;
mod gdi;
pub mod nvapi;
mod registry;
mod topology;

use std::collections::HashMap;

use npt_core::GammaRamp;

use crate::edid::Edid;
use crate::{BackendError, ColorBackend, ColorMode, DisplayId, DisplayInfo, identity};
use nvapi::{DisplayHandle, DvcApi, Nvapi};

pub use registry::os_description;

/// Per-display handles, refreshed by [`ColorBackend::displays`].
struct Target {
    gdi_name: String,
    nv_display: Option<DisplayHandle>,
    /// Which vibrance API works for this display, found during enumeration.
    dvc_api: Option<DvcApi>,
}

pub struct WindowsBackend {
    nvapi: Result<Nvapi, String>,
    targets: HashMap<DisplayId, Target>,
}

impl WindowsBackend {
    /// Never fails: without an NVIDIA driver, vibrance is simply unavailable.
    pub fn new() -> Self {
        let nvapi = Nvapi::load();
        if let Err(err) = &nvapi {
            tracing::info!("NVAPI unavailable: {err}");
        }
        Self {
            nvapi,
            targets: HashMap::new(),
        }
    }

    /// The loaded NVAPI, or why it could not be loaded.
    pub fn nvapi(&self) -> Result<&Nvapi, &str> {
        self.nvapi.as_ref().map_err(String::as_str)
    }

    fn target(&self, id: &DisplayId) -> Result<&Target, BackendError> {
        self.targets
            .get(id)
            .ok_or_else(|| BackendError::UnknownDisplay(id.clone()))
    }

    fn nv_display(&self, id: &DisplayId) -> Result<(&Nvapi, DisplayHandle, DvcApi), BackendError> {
        let nvapi = self
            .nvapi
            .as_ref()
            .map_err(|e| BackendError::Unsupported(e.clone()))?;
        let target = self.target(id)?;
        match (target.nv_display, target.dvc_api) {
            (Some(handle), Some(api)) => Ok((nvapi, handle, api)),
            _ => Err(BackendError::Unsupported(
                "digital vibrance is not available on this display".into(),
            )),
        }
    }
}

impl Default for WindowsBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl ColorBackend for WindowsBackend {
    fn displays(&mut self) -> Result<Vec<DisplayInfo>, BackendError> {
        let paths = topology::active_paths().map_err(BackendError::Failure)?;
        let adapters = gdi::display_devices();

        let edids: Vec<Option<Edid>> = paths
            .iter()
            .map(|p| registry::read_edid(&p.device_path).and_then(|bytes| Edid::parse(&bytes)))
            .collect();
        let ids = identity::disambiguate(
            paths
                .iter()
                .zip(&edids)
                .map(|(p, edid)| {
                    let model = identity::parse_device_path(&p.device_path).map(|(m, _)| m);
                    identity::base_id(edid.as_ref(), model.as_deref())
                })
                .collect(),
        );

        self.targets.clear();
        let mut displays = Vec::with_capacity(paths.len());
        for ((path, edid), id) in paths.into_iter().zip(edids).zip(ids) {
            let id = DisplayId(id);
            let mut notes = Vec::new();
            let device = adapters.get(&path.gdi_name);

            let (nv_display, dvc) = match &self.nvapi {
                Ok(nvapi) => match nvapi.display_handle(&path.gdi_name) {
                    Ok(handle) => match nvapi.dvc_info(handle) {
                        Ok(info) => (Some(handle), Some(info)),
                        Err(err) => {
                            notes.push(format!("NVIDIA driver refused digital vibrance: {err}"));
                            (Some(handle), None)
                        }
                    },
                    Err(_) => {
                        notes.push("not driven by an NVIDIA GPU: no digital vibrance".into());
                        (None, None)
                    }
                },
                Err(_) => {
                    notes.push("NVIDIA driver not found: no digital vibrance".into());
                    (None, None)
                }
            };
            let vibrance = dvc.map(|info| info.range());

            let gamma_ramp = gdi::read_ramp(&path.gdi_name).is_ok();
            if !gamma_ramp {
                notes.push("gamma ramp not readable on this display".into());
            }
            match path.color_mode {
                ColorMode::Hdr => {
                    notes.push("HDR is on: brightness/contrast/gamma have no effect".into())
                }
                ColorMode::WideColor => notes.push(
                    "Windows Auto Color Management is on: gamma ramps may have no visible effect"
                        .into(),
                ),
                _ => {}
            }

            let name = edid
                .as_ref()
                .and_then(|e| e.name.clone())
                .filter(|n| !n.is_empty())
                .or_else(|| (!path.friendly_name.is_empty()).then(|| path.friendly_name.clone()))
                .unwrap_or_else(|| "Generic monitor".into());

            displays.push(DisplayInfo {
                id: id.clone(),
                name,
                gdi_name: path.gdi_name.clone(),
                adapter: device.map(|d| d.adapter.clone()).unwrap_or_default(),
                primary: device.is_some_and(|d| d.primary),
                color_mode: path.color_mode,
                vibrance,
                gamma_ramp,
                notes,
            });
            self.targets.insert(
                id,
                Target {
                    gdi_name: path.gdi_name,
                    nv_display,
                    dvc_api: dvc.map(|info| info.api),
                },
            );
        }
        Ok(displays)
    }

    fn read_vibrance(&mut self, id: &DisplayId) -> Result<i32, BackendError> {
        let (nvapi, handle, _) = self.nv_display(id)?;
        Ok(nvapi
            .dvc_info(handle)
            .map_err(BackendError::Failure)?
            .current)
    }

    fn write_vibrance(&mut self, id: &DisplayId, level: i32) -> Result<(), BackendError> {
        let (nvapi, handle, api) = self.nv_display(id)?;
        nvapi
            .set_dvc_level(handle, api, level)
            .map_err(BackendError::Rejected)
    }

    fn read_ramp(&mut self, id: &DisplayId) -> Result<GammaRamp, BackendError> {
        gdi::read_ramp(&self.target(id)?.gdi_name).map_err(BackendError::Failure)
    }

    fn write_ramp(&mut self, id: &DisplayId, ramp: &GammaRamp) -> Result<(), BackendError> {
        gdi::write_ramp(&self.target(id)?.gdi_name, ramp)
    }
}
