//! GDI: adapter names and per-display gamma ramps.

use std::collections::HashMap;
use std::mem::size_of;

use npt_core::GammaRamp;
use windows::Win32::Graphics::Gdi::{
    CreateDCW, DISPLAY_DEVICE_PRIMARY_DEVICE, DISPLAY_DEVICEW, DeleteDC, EnumDisplayDevicesW, HDC,
};
use windows::Win32::UI::ColorSystem::{GetDeviceGammaRamp, SetDeviceGammaRamp};
use windows::core::{HSTRING, PCWSTR};

use super::topology::wide_to_string;
use crate::BackendError;

pub struct DisplayDevice {
    pub adapter: String,
    pub primary: bool,
}

/// GDI device name (`\\.\DISPLAYn`) → adapter description.
pub fn display_devices() -> HashMap<String, DisplayDevice> {
    let mut map = HashMap::new();
    for index in 0.. {
        let mut device = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        // SAFETY: `device.cb` is set as required; enumeration stops when it returns FALSE.
        if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), index, &mut device, 0) }.as_bool() {
            break;
        }
        map.insert(
            wide_to_string(&device.DeviceName),
            DisplayDevice {
                adapter: wide_to_string(&device.DeviceString),
                primary: (device.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE).0 != 0,
            },
        );
    }
    map
}

/// A device context for one display, deleted on drop.
pub(super) struct DisplayDc(pub(super) HDC);

impl DisplayDc {
    pub(super) fn open(gdi_name: &str) -> Result<Self, String> {
        // SAFETY: the name is a valid null-terminated wide string for the call.
        let dc = unsafe {
            CreateDCW(
                &HSTRING::from(gdi_name),
                PCWSTR::null(),
                PCWSTR::null(),
                None,
            )
        };
        if dc.is_invalid() {
            Err(format!("CreateDC failed for {gdi_name}"))
        } else {
            Ok(Self(dc))
        }
    }
}

impl Drop for DisplayDc {
    fn drop(&mut self) {
        // SAFETY: the DC was created by CreateDCW and is deleted exactly once.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

pub fn read_ramp(gdi_name: &str) -> Result<GammaRamp, String> {
    let dc = DisplayDc::open(gdi_name)?;
    let mut ramp = GammaRamp::identity();
    // SAFETY: GammaRamp is #[repr(C)] [[u16; 256]; 3], the layout GetDeviceGammaRamp expects.
    let ok = unsafe { GetDeviceGammaRamp(dc.0, (&raw mut ramp).cast()) };
    if ok.as_bool() {
        Ok(ramp)
    } else {
        Err(format!("GetDeviceGammaRamp failed for {gdi_name}"))
    }
}

pub fn write_ramp(gdi_name: &str, ramp: &GammaRamp) -> Result<(), BackendError> {
    let dc = DisplayDc::open(gdi_name).map_err(BackendError::Failure)?;
    // SAFETY: as in read_ramp; the buffer is only read.
    let ok = unsafe { SetDeviceGammaRamp(dc.0, (&raw const *ramp).cast()) };
    if ok.as_bool() {
        Ok(())
    } else {
        Err(BackendError::Rejected(
            "Windows refused this curve (SetDeviceGammaRamp returned FALSE); it is probably too far from neutral".into(),
        ))
    }
}
