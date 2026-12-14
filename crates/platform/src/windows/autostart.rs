//! "Start with Windows" through the per-user `Run` registry key (no admin rights needed).

use anyhow::{Context, Result};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::w;

const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE_NAME: windows::core::PCWSTR = w!("NVIDIA Profile Toggler");

/// Command line registered for autostart: this executable, started in the background.
pub fn command_line() -> Result<String> {
    let exe = std::env::current_exe().context("locating the executable")?;
    Ok(format!("\"{}\" --background", exe.display()))
}

/// The registered command line, if any.
pub fn registered() -> Result<Option<String>> {
    let mut size = 0u32;
    // SAFETY: size query with valid static strings.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE_NAME,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    check(status, "reading the autostart entry")?;
    let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
    // SAFETY: buffer holds `size` bytes as reported above.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE_NAME,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    check(status, "reading the autostart entry")?;
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Ok(Some(String::from_utf16_lossy(&buffer[..len])))
}

/// Adds, updates (e.g. after the executable moved) or removes the autostart entry.
pub fn set(enabled: bool) -> Result<()> {
    if !enabled {
        // SAFETY: valid static strings.
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE_NAME) };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        return check(status, "removing the autostart entry");
    }
    let command = command_line()?;
    if registered().ok().flatten().as_deref() == Some(command.as_str()) {
        return Ok(());
    }
    let wide: Vec<u16> = command.encode_utf16().chain([0]).collect();
    // SAFETY: data points to a null-terminated UTF-16 string of the given byte length.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE_NAME,
            REG_SZ.0,
            Some(wide.as_ptr().cast()),
            (wide.len() * 2) as u32,
        )
    };
    check(status, "writing the autostart entry")
}

fn check(status: WIN32_ERROR, what: &str) -> Result<()> {
    status
        .ok()
        .with_context(|| format!("{what} (HKCU\\…\\Run)"))
}
