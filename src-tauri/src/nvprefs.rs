//! Sets NVIDIA "Power management mode: Prefer maximum performance" for vmax.exe.
//!
//! On an idle desktop the NVIDIA GPU clocks down and NVENC time climbs from
//! ~6 ms to ~20 ms per frame, which caps the stream at 30 FPS. A driver profile
//! for this exe keeps the clocks up (Sunshine applies the same setting). The
//! change lives in the driver's own profile store, touches only a "VmaX"
//! profile, and is skipped quietly when there is no NVIDIA driver.

use std::ffi::c_void;

const UNICODE_MAX: usize = 2048;
type UStr = [u16; UNICODE_MAX];

// Layouts from nvapi.h (NVDRS_APPLICATION_V3, NVDRS_PROFILE_V1, NVDRS_SETTING_V1).
#[repr(C)]
struct Application {
    version: u32,
    is_predefined: u32,
    app_name: UStr,
    friendly_name: UStr,
    launcher: UStr,
    file_in_folder: UStr,
    flags: u32,
}

#[repr(C)]
struct Profile {
    version: u32,
    name: UStr,
    gpu_support: u32,
    is_predefined: u32,
    num_apps: u32,
    num_settings: u32,
}

#[repr(C)]
struct Setting {
    version: u32,
    name: UStr,
    id: u32,
    kind: u32,
    location: u32,
    is_current_predefined: u32,
    is_predefined_valid: u32,
    // Each value is a union whose largest member is NVDRS_BINARY_SETTING (4 + 4096 bytes).
    predefined: [u32; 1025],
    current: [u32; 1025],
}

// The driver rejects a wrong size through the version field; these keep it from ever being sent.
const _: () = assert!(size_of::<Application>() == 16_396);
const _: () = assert!(size_of::<Profile>() == 4_116);
const _: () = assert!(size_of::<Setting>() == 12_320);

const PREFERRED_PSTATE_ID: u32 = 0x1057_EB71;
const PREFERRED_PSTATE_PREFER_MAX: u32 = 1;
const DWORD_TYPE: u32 = 0;
const PROFILE_NAME: &str = "VmaX";

type Handle = *mut c_void;

fn version<T>(v: u32) -> u32 {
    size_of::<T>() as u32 | (v << 16)
}

fn ustr(text: &str) -> Box<UStr> {
    let mut out = Box::new([0u16; UNICODE_MAX]);
    for (slot, unit) in out.iter_mut().zip(text.encode_utf16().take(UNICODE_MAX - 1)) {
        *slot = unit;
    }
    out
}

fn zeroed<T>() -> Box<T> {
    // SAFETY: every field of these structs is an integer or integer array.
    unsafe { Box::new(std::mem::zeroed()) }
}

/// Runs the change in a child process: loading nvapi64.dll attaches a process to the
/// NVIDIA GPU, and on hybrid laptops that breaks Desktop Duplication of the iGPU display.
pub const HELPER_ARG: &str = "--nvprefs";

/// Best effort: logs the outcome and never fails the app.
pub fn prefer_max_performance() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // No NVIDIA driver installed: nothing to set.
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    if !std::path::Path::new(&system).join("System32").join("nvapi64.dll").exists() {
        return;
    }
    let output = std::env::current_exe().and_then(|exe| {
        std::process::Command::new(exe).arg(HELPER_ARG).creation_flags(CREATE_NO_WINDOW).output()
    });
    match output {
        Ok(out) if out.status.code() == Some(0) => tracing::info!("NVIDIA power mode set to prefer maximum performance for VmaX"),
        Ok(out) if out.status.code() == Some(1) => tracing::debug!("NVIDIA power mode already prefers maximum performance"),
        Ok(out) => tracing::info!(code = ?out.status.code(), error = %String::from_utf8_lossy(&out.stderr).trim(), "NVIDIA power mode not changed"),
        Err(error) => tracing::info!(%error, "NVIDIA power mode helper did not start"),
    }
}

/// Entry point of the helper process: 0 set, 1 already set, 2 not changed.
pub fn apply_exit_code() -> i32 {
    match apply() {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(error) => {
            eprintln!("{error}");
            2
        }
    }
}

fn apply() -> Result<bool, String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_name = exe
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("executable has no file name")?
        .to_lowercase();

    let dll: Vec<u16> = "nvapi64.dll\0".encode_utf16().collect();
    // SAFETY: plain Win32 calls with NUL-terminated names.
    let module = unsafe { LoadLibraryW(dll.as_ptr()) };
    if module.is_null() {
        return Err("no NVIDIA driver".into());
    }
    let query = unsafe { GetProcAddress(module, c"nvapi_QueryInterface".as_ptr().cast()) };
    if query.is_null() {
        return Err("nvapi_QueryInterface missing".into());
    }
    // SAFETY: nvapi_QueryInterface has this signature on every driver.
    let query: unsafe extern "C" fn(u32) -> *mut c_void = unsafe { std::mem::transmute(query) };
    let function = |id: u32| {
        // SAFETY: a null return means the driver lacks the function.
        let address = unsafe { query(id) };
        if address.is_null() { Err(format!("NvAPI function {id:#x} missing")) } else { Ok(address) }
    };

    // SAFETY: each address comes from nvapi_QueryInterface for the ID of the
    // function whose nvapi.h signature it is cast to.
    unsafe {
        let initialize: extern "C" fn() -> i32 = std::mem::transmute(function(0x0150_E828)?);
        let create_session: extern "C" fn(*mut Handle) -> i32 = std::mem::transmute(function(0x0694_D52E)?);
        let destroy_session: extern "C" fn(Handle) -> i32 = std::mem::transmute(function(0xDAD9_CFF8)?);
        let load_settings: extern "C" fn(Handle) -> i32 = std::mem::transmute(function(0x375D_BD6B)?);
        let save_settings: extern "C" fn(Handle) -> i32 = std::mem::transmute(function(0xFCBC_7E14)?);
        let find_application: extern "C" fn(Handle, *const u16, *mut Handle, *mut Application) -> i32 =
            std::mem::transmute(function(0xEEE5_66B2)?);
        let find_profile: extern "C" fn(Handle, *const u16, *mut Handle) -> i32 =
            std::mem::transmute(function(0x7E4A_9A0B)?);
        let create_profile: extern "C" fn(Handle, *mut Profile, *mut Handle) -> i32 =
            std::mem::transmute(function(0xCC17_6068)?);
        let create_application: extern "C" fn(Handle, Handle, *mut Application) -> i32 =
            std::mem::transmute(function(0x4347_A9DE)?);
        let get_setting: extern "C" fn(Handle, Handle, u32, *mut Setting) -> i32 =
            std::mem::transmute(function(0x73BF_8338)?);
        let set_setting: extern "C" fn(Handle, Handle, *mut Setting) -> i32 =
            std::mem::transmute(function(0x577D_D202)?);

        let check = |what: &str, status: i32| {
            if status == 0 { Ok(()) } else { Err(format!("{what} failed with NvAPI status {status}")) }
        };
        check("NvAPI_Initialize", initialize())?;
        let mut session: Handle = std::ptr::null_mut();
        check("DRS_CreateSession", create_session(&mut session))?;

        let result = (|| {
            check("DRS_LoadSettings", load_settings(session))?;
            let app_name = ustr(&exe_name);
            let mut profile: Handle = std::ptr::null_mut();
            let mut found = zeroed::<Application>();
            found.version = version::<Application>(3);
            if find_application(session, app_name.as_ptr(), &mut profile, &mut *found) != 0 {
                let profile_name = ustr(PROFILE_NAME);
                if find_profile(session, profile_name.as_ptr(), &mut profile) != 0 {
                    let mut info = zeroed::<Profile>();
                    info.version = version::<Profile>(1);
                    info.name = *profile_name;
                    check("DRS_CreateProfile", create_profile(session, &mut *info, &mut profile))?;
                }
                let mut app = zeroed::<Application>();
                app.version = version::<Application>(3);
                app.app_name = *app_name;
                app.friendly_name = *ustr(PROFILE_NAME);
                check("DRS_CreateApplication", create_application(session, profile, &mut *app))?;
            }

            let mut current = zeroed::<Setting>();
            current.version = version::<Setting>(1);
            if get_setting(session, profile, PREFERRED_PSTATE_ID, &mut *current) == 0
                && current.current[0] == PREFERRED_PSTATE_PREFER_MAX
            {
                return Ok(false);
            }
            let mut setting = zeroed::<Setting>();
            setting.version = version::<Setting>(1);
            setting.id = PREFERRED_PSTATE_ID;
            setting.kind = DWORD_TYPE;
            setting.current[0] = PREFERRED_PSTATE_PREFER_MAX;
            check("DRS_SetSetting", set_setting(session, profile, &mut *setting))?;
            check("DRS_SaveSettings", save_settings(session))?;
            Ok(true)
        })();
        destroy_session(session);
        result
    }
}
