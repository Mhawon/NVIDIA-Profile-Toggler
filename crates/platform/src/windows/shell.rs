//! Opening files and folders for the user.

use std::path::Path;

use anyhow::Result;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

/// Opens a folder in Explorer.
pub fn open_folder(path: &Path) -> Result<()> {
    let folder = HSTRING::from(path.as_os_str());
    execute(PCWSTR(folder.as_ptr()), PCWSTR::null())
}

/// Opens a text file in Notepad (TOML files usually have no associated editor).
pub fn edit_text_file(path: &Path) -> Result<()> {
    let quoted = HSTRING::from(format!("\"{}\"", path.display()));
    execute(w!("notepad.exe"), PCWSTR(quoted.as_ptr()))
}

fn execute(file: PCWSTR, parameters: PCWSTR) -> Result<()> {
    // SAFETY: all strings are valid and null-terminated for the duration of the call.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            file,
            parameters,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW returns a value greater than 32 on success.
    if result.0 as usize <= 32 {
        anyhow::bail!("the shell refused to open it (error {})", result.0 as usize);
    }
    Ok(())
}
