//! Minimal, dynamically loaded NVAPI.
//!
//! `nvapi64.dll` ships with the NVIDIA driver. Functions are resolved through
//! `nvapi_QueryInterface` by ID. The digital vibrance functions are not part of the
//! public NVAPI headers; their IDs and layouts match what NvAPIWrapper (used by the
//! legacy app) and the NVIDIA Control Panel rely on. Every call is checked, so an
//! unsupported driver degrades to "no vibrance" instead of misbehaving.

use std::ffi::{CStr, CString, c_char, c_void};
use std::mem::size_of;

use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{s, w};

type Status = i32;
const OK: Status = 0;
type ShortString = [c_char; 64];

/// Opaque `NvDisplayHandle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct DisplayHandle(*mut c_void);
#[derive(Debug, Clone, Copy)]
#[repr(transparent)]
struct GpuHandle(*mut c_void);

// SAFETY: NVAPI handles are opaque driver-side identifiers, not thread-affine pointers.
unsafe impl Send for DisplayHandle {}

mod id {
    pub const INITIALIZE: u32 = 0x0150_E828;
    pub const UNLOAD: u32 = 0xD22B_DD7E;
    pub const GET_ERROR_MESSAGE: u32 = 0x6C2D_048C;
    pub const GET_INTERFACE_VERSION_STRING: u32 = 0x0105_3FA5;
    pub const SYS_GET_DRIVER_AND_BRANCH_VERSION: u32 = 0x2926_AAAD;
    pub const GET_ASSOCIATED_NVIDIA_DISPLAY_HANDLE: u32 = 0x35C2_9134;
    pub const GET_PHYSICAL_GPUS_FROM_DISPLAY: u32 = 0x34EF_9506;
    pub const GPU_GET_FULL_NAME: u32 = 0xCEEE_8E9F;
    pub const GET_DVC_INFO: u32 = 0x4085_DE45;
    pub const GET_DVC_INFO_EX: u32 = 0x0E45_002D;
    pub const SET_DVC_LEVEL: u32 = 0x1724_09B4;
    pub const SET_DVC_LEVEL_EX: u32 = 0x4A82_C2B1;
}

type QueryInterfaceFn = unsafe extern "C" fn(u32) -> *mut c_void;
type NoArgFn = unsafe extern "C" fn() -> Status;
type ErrorMessageFn = unsafe extern "C" fn(Status, *mut ShortString) -> Status;
type InterfaceVersionFn = unsafe extern "C" fn(*mut ShortString) -> Status;
type DriverVersionFn = unsafe extern "C" fn(*mut u32, *mut ShortString) -> Status;
type DisplayHandleFn = unsafe extern "C" fn(*const c_char, *mut DisplayHandle) -> Status;
type GpusFromDisplayFn =
    unsafe extern "C" fn(DisplayHandle, *mut [GpuHandle; 64], *mut u32) -> Status;
type GpuNameFn = unsafe extern "C" fn(GpuHandle, *mut ShortString) -> Status;
type GetDvcInfoFn = unsafe extern "C" fn(DisplayHandle, u32, *mut DvcInfo) -> Status;
type GetDvcInfoExFn = unsafe extern "C" fn(DisplayHandle, u32, *mut DvcInfoEx) -> Status;
type SetDvcLevelFn = unsafe extern "C" fn(DisplayHandle, u32, i32) -> Status;
type SetDvcLevelExFn = unsafe extern "C" fn(DisplayHandle, u32, *mut DvcInfoEx) -> Status;

/// `NV_DISPLAY_DVC_INFO` (legacy API, default level is implicitly 0).
#[repr(C)]
#[derive(Default)]
struct DvcInfo {
    version: u32,
    current: i32,
    min: i32,
    max: i32,
}

/// `NV_DISPLAY_DVC_INFO_EX`.
#[repr(C)]
#[derive(Default)]
struct DvcInfoEx {
    version: u32,
    current: i32,
    min: i32,
    max: i32,
    default: i32,
}

const fn struct_version<T>(version: u32) -> u32 {
    size_of::<T>() as u32 | (version << 16)
}

/// Output 0 means "the display's default output", as NvAPIWrapper uses it.
const DEFAULT_OUTPUT: u32 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DvcApi {
    Modern,
    Legacy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DvcInfoOut {
    pub current: i32,
    pub min: i32,
    pub max: i32,
    pub default: i32,
    pub api: DvcApi,
}

impl DvcInfoOut {
    pub fn range(&self) -> crate::VibranceRange {
        crate::VibranceRange {
            min: self.min,
            max: self.max,
            default: self.default,
        }
    }
}

pub struct Nvapi {
    module: HMODULE,
    unload: Option<NoArgFn>,
    error_message: Option<ErrorMessageFn>,
    interface_version: Option<InterfaceVersionFn>,
    driver_version: Option<DriverVersionFn>,
    display_handle: DisplayHandleFn,
    gpus_from_display: Option<GpusFromDisplayFn>,
    gpu_name: Option<GpuNameFn>,
    get_dvc_info: Option<GetDvcInfoFn>,
    get_dvc_info_ex: Option<GetDvcInfoExFn>,
    set_dvc_level: Option<SetDvcLevelFn>,
    set_dvc_level_ex: Option<SetDvcLevelExFn>,
}

impl Nvapi {
    /// Loads `nvapi64.dll` from System32 only (never from the app or working directory).
    pub fn load() -> Result<Self, String> {
        // SAFETY: plain library load restricted to System32.
        let module =
            unsafe { LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
                .map_err(|e| format!("nvapi64.dll not found ({e})"))?;
        match Self::init(module) {
            Ok(nvapi) => Ok(nvapi),
            Err(err) => {
                // SAFETY: module was loaded above and is not used afterwards.
                let _ = unsafe { FreeLibrary(module) };
                Err(err)
            }
        }
    }

    fn init(module: HMODULE) -> Result<Self, String> {
        // SAFETY: the export name is a valid C string.
        let query = unsafe { GetProcAddress(module, s!("nvapi_QueryInterface")) }
            .ok_or("nvapi_QueryInterface export missing")?;
        // SAFETY: nvapi_QueryInterface has this signature in every NVAPI version.
        let query: QueryInterfaceFn = unsafe { std::mem::transmute(query) };

        macro_rules! resolve {
            ($id:expr, $ty:ty) => {{
                // SAFETY: QueryInterface returns null or the function for this ID.
                let ptr = unsafe { query($id) };
                // SAFETY: a non-null pointer for this ID has the documented signature `$ty`.
                (!ptr.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, $ty>(ptr) })
            }};
        }

        let initialize = resolve!(id::INITIALIZE, NoArgFn).ok_or("NvAPI_Initialize missing")?;
        // SAFETY: no preconditions.
        let status = unsafe { initialize() };
        if status != OK {
            return Err(format!("NvAPI_Initialize failed with status {status}"));
        }
        Ok(Self {
            module,
            unload: resolve!(id::UNLOAD, NoArgFn),
            error_message: resolve!(id::GET_ERROR_MESSAGE, ErrorMessageFn),
            interface_version: resolve!(id::GET_INTERFACE_VERSION_STRING, InterfaceVersionFn),
            driver_version: resolve!(id::SYS_GET_DRIVER_AND_BRANCH_VERSION, DriverVersionFn),
            display_handle: resolve!(id::GET_ASSOCIATED_NVIDIA_DISPLAY_HANDLE, DisplayHandleFn)
                .ok_or("NvAPI_GetAssociatedNvidiaDisplayHandle missing")?,
            gpus_from_display: resolve!(id::GET_PHYSICAL_GPUS_FROM_DISPLAY, GpusFromDisplayFn),
            gpu_name: resolve!(id::GPU_GET_FULL_NAME, GpuNameFn),
            get_dvc_info: resolve!(id::GET_DVC_INFO, GetDvcInfoFn),
            get_dvc_info_ex: resolve!(id::GET_DVC_INFO_EX, GetDvcInfoExFn),
            set_dvc_level: resolve!(id::SET_DVC_LEVEL, SetDvcLevelFn),
            set_dvc_level_ex: resolve!(id::SET_DVC_LEVEL_EX, SetDvcLevelExFn),
        })
    }

    fn describe(&self, status: Status) -> String {
        let mut buf: ShortString = [0; 64];
        match self.error_message {
            // SAFETY: buf is a 64-char buffer as NvAPI_GetErrorMessage expects.
            Some(f) if unsafe { f(status, &mut buf) } == OK => {
                format!("{} ({status})", short_string(&buf))
            }
            _ => format!("NVAPI status {status}"),
        }
    }

    fn check(&self, status: Status) -> Result<(), String> {
        if status == OK {
            Ok(())
        } else {
            Err(self.describe(status))
        }
    }

    /// e.g. "NVidia Complete Version 1.10".
    pub fn interface_version(&self) -> Option<String> {
        let f = self.interface_version?;
        let mut buf: ShortString = [0; 64];
        // SAFETY: 64-char output buffer.
        (unsafe { f(&mut buf) } == OK).then(|| short_string(&buf))
    }

    /// e.g. "566.36 (r566_31)".
    pub fn driver_version(&self) -> Option<String> {
        let f = self.driver_version?;
        let (mut version, mut branch) = (0u32, [0 as c_char; 64]);
        // SAFETY: valid output pointers.
        (unsafe { f(&mut version, &mut branch) } == OK).then(|| {
            format!(
                "{}.{:02} ({})",
                version / 100,
                version % 100,
                short_string(&branch)
            )
        })
    }

    /// The NVIDIA display handle for a GDI name (`\\.\DISPLAY1`); fails for non-NVIDIA displays.
    pub fn display_handle(&self, gdi_name: &str) -> Result<DisplayHandle, String> {
        let name = CString::new(gdi_name).map_err(|e| e.to_string())?;
        let mut handle = DisplayHandle(std::ptr::null_mut());
        // SAFETY: name is a valid C string; handle is a valid output pointer.
        self.check(unsafe { (self.display_handle)(name.as_ptr(), &mut handle) })?;
        Ok(handle)
    }

    /// Full name of the first GPU driving `display`.
    pub fn gpu_name(&self, display: DisplayHandle) -> Option<String> {
        let (gpus_from_display, gpu_name) = (self.gpus_from_display?, self.gpu_name?);
        let mut gpus = [GpuHandle(std::ptr::null_mut()); 64];
        let mut count = 0u32;
        // SAFETY: 64-entry output array and count pointer, as the API expects.
        if unsafe { gpus_from_display(display, &mut gpus, &mut count) } != OK || count == 0 {
            return None;
        }
        let mut buf: ShortString = [0; 64];
        // SAFETY: valid GPU handle from above and a 64-char buffer.
        (unsafe { gpu_name(gpus[0], &mut buf) } == OK).then(|| short_string(&buf))
    }

    /// Current vibrance and range, trying the modern API first like NvAPIWrapper does.
    pub fn dvc_info(&self, display: DisplayHandle) -> Result<DvcInfoOut, String> {
        let mut last_error = "digital vibrance API not available in this driver".to_owned();
        if let Some(f) = self.get_dvc_info_ex {
            let mut info = DvcInfoEx {
                version: struct_version::<DvcInfoEx>(1),
                ..Default::default()
            };
            // SAFETY: versioned struct with the size encoded in `version`.
            match self.check(unsafe { f(display, DEFAULT_OUTPUT, &mut info) }) {
                Ok(()) if !(info.min == 0 && info.max == 0 && info.current == 0) => {
                    return Ok(DvcInfoOut {
                        current: info.current,
                        min: info.min,
                        max: info.max,
                        default: info.default,
                        api: DvcApi::Modern,
                    });
                }
                Ok(()) => last_error = "driver returned an empty vibrance range".into(),
                Err(e) => last_error = e,
            }
        }
        if let Some(f) = self.get_dvc_info {
            let mut info = DvcInfo {
                version: struct_version::<DvcInfo>(1),
                ..Default::default()
            };
            // SAFETY: as above.
            match self.check(unsafe { f(display, DEFAULT_OUTPUT, &mut info) }) {
                Ok(()) if !(info.min == 0 && info.max == 0 && info.current == 0) => {
                    return Ok(DvcInfoOut {
                        current: info.current,
                        min: info.min,
                        max: info.max,
                        default: 0,
                        api: DvcApi::Legacy,
                    });
                }
                Ok(()) => {}
                Err(e) => last_error = e,
            }
        }
        Err(last_error)
    }

    /// Sets the raw vibrance level with the API that [`Self::dvc_info`] reported for this display.
    pub fn set_dvc_level(
        &self,
        display: DisplayHandle,
        api: DvcApi,
        level: i32,
    ) -> Result<(), String> {
        match api {
            DvcApi::Modern => {
                let f = self.set_dvc_level_ex.ok_or("NvAPI_SetDVCLevelEx missing")?;
                let mut info = DvcInfoEx {
                    version: struct_version::<DvcInfoEx>(1),
                    current: level,
                    ..Default::default()
                };
                // SAFETY: versioned struct, only `current` is read by the driver.
                self.check(unsafe { f(display, DEFAULT_OUTPUT, &mut info) })
            }
            DvcApi::Legacy => {
                let f = self.set_dvc_level.ok_or("NvAPI_SetDVCLevel missing")?;
                // SAFETY: plain values.
                self.check(unsafe { f(display, DEFAULT_OUTPUT, level) })
            }
        }
    }
}

impl Drop for Nvapi {
    fn drop(&mut self) {
        if let Some(unload) = self.unload {
            // SAFETY: NVAPI was initialized in `init`.
            unsafe { unload() };
        }
        // SAFETY: the module was loaded in `load` and no function pointer outlives self.
        let _ = unsafe { FreeLibrary(self.module) };
    }
}

fn short_string(buf: &ShortString) -> String {
    // SAFETY: the buffer is zero-initialized, so it is always null-terminated within 64 bytes
    // unless the driver filled all 64; guard that case explicitly.
    if !buf.contains(&0) {
        return String::new();
    }
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .trim()
        .to_owned()
}
