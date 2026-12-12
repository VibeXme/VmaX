//! Starts VmaX as administrator by default, through the normal Windows prompt.
//!
//! Windows drops input sent to an administrator window (Task Manager, installers) by a
//! normal process, so a viewer cannot control those windows unless VmaX is elevated.
//! Declining the prompt, or turning the setting off, runs VmaX normally.

use std::path::PathBuf;
use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION_TYPE, TOKEN_QUERY, TokenElevationType,
    TokenElevationTypeLimited,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, ChangeWindowMessageFilterEx, FindWindowW, GetWindowThreadProcessId,
    MSGFLT_ALLOW, SMTO_NORMAL, SW_SHOWNORMAL, SendMessageTimeoutW, WM_COPYDATA,
};
use windows::core::{HSTRING, PCWSTR, w};

const WAIT_ARG: &str = "--wait-for-vmax=";
/// `WMCOPYDATA_SINGLE_INSTANCE_DATA_NUL` in tauri-plugin-single-instance 2.5.
const SINGLE_INSTANCE_DATA: usize = 1543;

fn opt_out_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("com.vmax.app").join("no-admin"))
}

pub fn enabled() -> bool {
    !opt_out_file().is_some_and(|file| file.exists())
}

pub fn set_enabled(on: bool) -> Result<(), String> {
    let file = opt_out_file().ok_or("Could not find the VmaX settings folder.")?;
    if on {
        match std::fs::remove_file(file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        }
    } else {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        }
        std::fs::write(file, "").map_err(|error| error.to_string())
    }
}

/// True for an administrator account running without administrator rights. Standard accounts
/// are left alone: their prompt would start VmaX as a different user, without this user's settings.
fn can_elevate() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut kind = TOKEN_ELEVATION_TYPE::default();
        let mut len = 0;
        let read = GetTokenInformation(
            token,
            TokenElevationType,
            Some((&raw mut kind).cast()),
            size_of::<TOKEN_ELEVATION_TYPE>() as u32,
            &mut len,
        );
        let _ = CloseHandle(token);
        read.is_ok() && kind == TokenElevationTypeLimited
    }
}

/// Arguments for the elevated copy. One that could break out of its quotes is dropped,
/// because an invite link comes from outside VmaX.
fn relaunch_args(args: &[String]) -> String {
    let mut line = format!("{WAIT_ARG}{}", std::process::id());
    for arg in args.iter().filter(|arg| !arg.contains('"') && !arg.ends_with('\\')) {
        line.push_str(&format!(" \"{arg}\""));
    }
    line
}

/// Shows the Windows prompt. True when an elevated copy started, so this one must exit.
pub fn relaunch(args: &[String]) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            &HSTRING::from(exe.as_os_str()),
            &HSTRING::from(relaunch_args(args)),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    result.0 as isize > 32
}

fn running_instance() -> Option<HWND> {
    unsafe { FindWindowW(w!("com.vmax.app-sic"), w!("com.vmax.app-siw")) }.ok()
}

/// Hands this launch (an invite link, or a plain double-click) to the VmaX already open.
/// The single-instance plugin cannot do it when only the open copy is elevated.
fn forward_to(window: HWND, args: &[String]) {
    let mut data = std::env::current_dir().unwrap_or_default().to_string_lossy().into_owned();
    for arg in std::env::args().take(1).chain(args.iter().cloned()) {
        data.push('\0');
        data.push_str(&arg);
    }
    let payload = COPYDATASTRUCT {
        dwData: SINGLE_INSTANCE_DATA,
        cbData: data.len() as u32,
        lpData: data.as_ptr() as *mut _,
    };
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        SendMessageTimeoutW(
            window,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&raw const payload as isize),
            SMTO_NORMAL,
            Duration::from_secs(10).as_millis() as u32,
            None,
        );
    }
}

/// Runs before the app is built. True when another process takes over and this one must exit.
pub fn take_over_startup() -> bool {
    let args: Vec<String> =
        std::env::args_os().skip(1).map(|arg| arg.to_string_lossy().into_owned()).collect();
    // The relaunched copy never asks again, whatever rights it ended up with.
    if args.iter().any(|arg| arg.starts_with(WAIT_ARG)) || !can_elevate() {
        return false;
    }
    if let Some(window) = running_instance() {
        forward_to(window, &args);
        return true;
    }
    enabled() && relaunch(&args)
}

/// Lets links opened from a normal browser reach an elevated VmaX. Only this message is allowed.
pub fn accept_forwarded_links() {
    if let Some(window) = running_instance()
        && let Err(error) =
            unsafe { ChangeWindowMessageFilterEx(window, WM_COPYDATA, MSGFLT_ALLOW, None) }
    {
        tracing::warn!(%error, "links opened while VmaX runs as administrator may not arrive");
    }
}

#[cfg(test)]
#[test]
fn links_cannot_add_arguments_to_the_elevated_copy() {
    let args = ["--minimized", "vmax://join/a b", "vmax://x\" --evil", "x\\"].map(String::from);
    assert_eq!(
        relaunch_args(&args),
        format!("{WAIT_ARG}{} \"--minimized\" \"vmax://join/a b\"", std::process::id())
    );
}
