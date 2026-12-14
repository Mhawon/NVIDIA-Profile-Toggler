//! Registry reads: monitor EDID and OS version. No admin rights needed.

use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::core::HSTRING;

use crate::identity::parse_device_path;

/// Raw EDID of the monitor behind a DisplayConfig device path.
pub fn read_edid(device_path: &str) -> Option<Vec<u8>> {
    let (_, key) = parse_device_path(device_path)?;
    read_binary(&key, "EDID")
}

/// e.g. "Windows 11 Pro 24H2 (build 26100.2605)".
pub fn os_description() -> String {
    const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build: u32 = read_string(KEY, "CurrentBuildNumber")
        .and_then(|b| b.parse().ok())
        .unwrap_or(0);
    let mut product = read_string(KEY, "ProductName").unwrap_or_else(|| "Windows".into());
    // Windows 11 still reports "Windows 10" in ProductName.
    if build >= 22000 {
        product = product.replacen("Windows 10", "Windows 11", 1);
    }
    let version = read_string(KEY, "DisplayVersion").unwrap_or_default();
    let ubr = read_dword(KEY, "UBR").unwrap_or(0);
    let version = if version.is_empty() {
        String::new()
    } else {
        format!(" {version}")
    };
    format!("{product}{version} (build {build}.{ubr})")
}

fn read_binary(key: &str, value: &str) -> Option<Vec<u8>> {
    let mut size = 0u32;
    // SAFETY: first call only queries the size.
    let err = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut size),
        )
    };
    if err.is_err() || size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    // SAFETY: buf holds `size` bytes, as passed.
    let err = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if err.is_err() {
        return None;
    }
    buf.truncate(size as usize);
    Some(buf)
}

fn read_string(key: &str, value: &str) -> Option<String> {
    let mut buf = [0u16; 256];
    let mut size = size_of_val(&buf) as u32;
    // SAFETY: buf holds `size` bytes, as passed.
    let err = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    err.is_ok().then(|| super::topology::wide_to_string(&buf))
}

fn read_dword(key: &str, value: &str) -> Option<u32> {
    let mut data = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: data is a u32 and size says so.
    let err = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast()),
            Some(&mut size),
        )
    };
    err.is_ok().then_some(data)
}
