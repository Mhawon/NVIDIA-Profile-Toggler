//! Active display paths from the DisplayConfig API.

use std::mem::size_of;

use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_DEVICE_INFO_TYPE, DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO,
    DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
    QueryDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, LUID};

use crate::ColorMode;

pub struct ActivePath {
    pub gdi_name: String,
    pub friendly_name: String,
    pub device_path: String,
    pub color_mode: ColorMode,
}

pub fn active_paths() -> Result<Vec<ActivePath>, String> {
    // The topology can change between the two calls: retry on a too-small buffer.
    let mut attempts = 0;
    let paths = loop {
        let (mut n_paths, mut n_modes) = (0u32, 0u32);
        // SAFETY: both pointers reference valid u32s.
        let err = unsafe {
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n_paths, &mut n_modes)
        };
        if err != ERROR_SUCCESS {
            return Err(format!("GetDisplayConfigBufferSizes failed: {err:?}"));
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); n_paths as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); n_modes as usize];
        // SAFETY: the arrays have exactly the sizes passed in.
        let err = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut n_paths,
                paths.as_mut_ptr(),
                &mut n_modes,
                modes.as_mut_ptr(),
                None,
            )
        };
        attempts += 1;
        if err == ERROR_INSUFFICIENT_BUFFER && attempts < 5 {
            continue;
        }
        if err != ERROR_SUCCESS {
            return Err(format!("QueryDisplayConfig failed: {err:?}"));
        }
        paths.truncate(n_paths as usize);
        break paths;
    };

    let mut result = Vec::new();
    for path in &paths {
        let source = &path.sourceInfo;
        let target = &path.targetInfo;

        let mut source_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: header(
                DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(),
                source.adapterId,
                source.id,
            ),
            ..Default::default()
        };
        // SAFETY: header.size matches the struct the header is embedded in.
        if unsafe { DisplayConfigGetDeviceInfo(&mut source_name.header) } != 0 {
            continue;
        }

        let mut target_name = DISPLAYCONFIG_TARGET_DEVICE_NAME {
            header: header(
                DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(),
                target.adapterId,
                target.id,
            ),
            ..Default::default()
        };
        // SAFETY: as above. On failure the names stay empty.
        let target_ok = unsafe { DisplayConfigGetDeviceInfo(&mut target_name.header) } == 0;

        result.push(ActivePath {
            gdi_name: wide_to_string(&source_name.viewGdiDeviceName),
            friendly_name: if target_ok {
                wide_to_string(&target_name.monitorFriendlyDeviceName)
            } else {
                String::new()
            },
            device_path: if target_ok {
                wide_to_string(&target_name.monitorDevicePath)
            } else {
                String::new()
            },
            color_mode: color_mode(target.adapterId, target.id),
        });
    }
    Ok(result)
}

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2` (Windows 11 24H2+), not in windows-rs yet.
#[repr(C)]
#[derive(Default)]
struct AdvancedColorInfo2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32,
    color_encoding: u32,
    bits_per_color_channel: u32,
    active_color_mode: u32,
}
const GET_ADVANCED_COLOR_INFO_2: DISPLAYCONFIG_DEVICE_INFO_TYPE =
    DISPLAYCONFIG_DEVICE_INFO_TYPE(15);
const ACTIVE_COLOR_MODE_WCG: u32 = 1;
const ACTIVE_COLOR_MODE_HDR: u32 = 2;

fn color_mode(adapter: LUID, id: u32) -> ColorMode {
    let mut info2 = AdvancedColorInfo2 {
        header: header(
            GET_ADVANCED_COLOR_INFO_2,
            size_of::<AdvancedColorInfo2>(),
            adapter,
            id,
        ),
        ..Default::default()
    };
    // SAFETY: header.size matches AdvancedColorInfo2, whose layout follows the Windows SDK.
    if unsafe { DisplayConfigGetDeviceInfo(&mut info2.header) } == 0 {
        return match info2.active_color_mode {
            ACTIVE_COLOR_MODE_HDR => ColorMode::Hdr,
            ACTIVE_COLOR_MODE_WCG => ColorMode::WideColor,
            _ => ColorMode::Sdr,
        };
    }

    // Older Windows: "advanced color enabled" means HDR.
    let mut info = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
        header: header(
            DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(),
            adapter,
            id,
        ),
        ..Default::default()
    };
    // SAFETY: header.size matches the struct.
    if unsafe { DisplayConfigGetDeviceInfo(&mut info.header) } != 0 {
        return ColorMode::Unknown;
    }
    // SAFETY: reading the plain u32 view of the bitfield union.
    let bits = unsafe { info.Anonymous.value };
    if bits & 0b10 != 0 {
        ColorMode::Hdr
    } else {
        ColorMode::Sdr
    }
}

fn header(
    kind: DISPLAYCONFIG_DEVICE_INFO_TYPE,
    size: usize,
    adapter: LUID,
    id: u32,
) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: size as u32,
        adapterId: adapter,
        id,
    }
}

pub fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}
