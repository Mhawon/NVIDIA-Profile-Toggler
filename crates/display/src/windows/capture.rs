//! GDI display capture for software preview rendering.

use std::mem::size_of;
use std::slice;

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GdiFlush, GetDeviceCaps, HALFTONE, HBITMAP, HDC, HGDIOBJ, HORZRES,
    SRCCOPY, SelectObject, SetBrushOrgEx, SetStretchBltMode, StretchBlt, VERTRES,
};

use super::gdi::DisplayDc;

/// A top-down BGRA capture of one display.
#[derive(Clone)]
pub struct Capture {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// Captures and optionally downscales one display.
pub fn capture_display(gdi_name: &str, max_width: u32) -> Result<Capture, String> {
    let source = DisplayDc::open(gdi_name)?;
    // SAFETY: `source` is a valid display device context for the duration of this call.
    let source_width = unsafe { GetDeviceCaps(Some(source.0), HORZRES) };
    // SAFETY: `source` is a valid display device context for the duration of this call.
    let source_height = unsafe { GetDeviceCaps(Some(source.0), VERTRES) };
    if source_width <= 0 || source_height <= 0 {
        return Err(format!("Display {gdi_name} has an invalid size."));
    }

    let source_width = source_width as u32;
    let source_height = source_height as u32;
    let width = source_width.min(max_width.max(1));
    let height = ((u64::from(source_height) * u64::from(width)) / u64::from(source_width))
        .max(1)
        .try_into()
        .map_err(|_| format!("Display {gdi_name} is too tall to capture."))?;

    let width_i32 = i32::try_from(width).map_err(|_| "Capture width exceeds GDI limits.")?;
    let height_i32 = i32::try_from(height).map_err(|_| "Capture height exceeds GDI limits.")?;

    // SAFETY: `source` is valid and the returned memory DC is owned by `memory`.
    let memory_dc = unsafe { CreateCompatibleDC(Some(source.0)) };
    if memory_dc.is_invalid() {
        return Err(format!("CreateCompatibleDC failed for {gdi_name}"));
    }
    let memory = MemoryDc(memory_dc);

    let mut bits = std::ptr::null_mut();
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width_i32,
            biHeight: -height_i32,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: `info` and `bits` are valid writable buffers; the bitmap remains owned below.
    let bitmap =
        unsafe { CreateDIBSection(Some(memory.0), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
            .map_err(|error| format!("CreateDIBSection failed for {gdi_name}: {error}"))?;
    let mut selected = SelectedBitmap {
        dc: memory.0,
        bitmap,
        old: None,
    };
    if bits.is_null() {
        return Err(format!(
            "CreateDIBSection returned no pixel buffer for {gdi_name}"
        ));
    }
    // SAFETY: `memory` is valid and `bitmap` is a valid bitmap compatible with this DC.
    let old = unsafe { SelectObject(memory.0, bitmap.into()) };
    if old.is_invalid() {
        return Err(format!("SelectObject failed for {gdi_name}"));
    }
    selected.old = Some(old);

    // SAFETY: `memory` is a valid DC and HALFTONE is a supported stretch mode.
    if unsafe { SetStretchBltMode(memory.0, HALFTONE) } == 0 {
        return Err(format!("SetStretchBltMode failed for {gdi_name}"));
    }
    // SAFETY: `memory` is valid; no previous brush origin is requested.
    if !unsafe { SetBrushOrgEx(memory.0, 0, 0, None) }.as_bool() {
        return Err(format!("SetBrushOrgEx failed for {gdi_name}"));
    }
    // SAFETY: both DCs are valid, the requested rectangles fit their associated surfaces,
    // and the selected DIB is writable for the destination rectangle.
    if !unsafe {
        StretchBlt(
            memory.0,
            0,
            0,
            width_i32,
            height_i32,
            Some(source.0),
            0,
            0,
            source_width as i32,
            source_height as i32,
            SRCCOPY,
        )
    }
    .as_bool()
    {
        return Err(format!("StretchBlt failed for {gdi_name}"));
    }
    // SAFETY: GDI has received only valid drawing operations for the current thread.
    if !unsafe { GdiFlush() }.as_bool() {
        return Err(format!("GdiFlush failed for {gdi_name}"));
    }

    let byte_len = usize::try_from(u64::from(width) * u64::from(height) * 4)
        .map_err(|_| "Capture is too large to allocate.")?;
    // SAFETY: `bits` points to the 32bpp DIB's top-down pixel storage, which remains valid
    // while `selected` owns the bitmap; `byte_len` exactly covers that storage.
    let bgra = unsafe { slice::from_raw_parts(bits.cast::<u8>(), byte_len) }.to_vec();

    Ok(Capture {
        width,
        height,
        bgra,
    })
}

struct MemoryDc(HDC);

impl Drop for MemoryDc {
    fn drop(&mut self) {
        // SAFETY: this DC was created by CreateCompatibleDC and is deleted exactly once.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

struct SelectedBitmap {
    dc: HDC,
    bitmap: HBITMAP,
    old: Option<HGDIOBJ>,
}

impl Drop for SelectedBitmap {
    fn drop(&mut self) {
        if let Some(old) = self.old {
            // SAFETY: `old` came from selecting `bitmap` into `dc`, so it restores the DC.
            let _ = unsafe { SelectObject(self.dc, old) };
        }
        // SAFETY: the bitmap is no longer selected into its DC and is deleted exactly once.
        let _ = unsafe { DeleteObject(self.bitmap.into()) };
    }
}
