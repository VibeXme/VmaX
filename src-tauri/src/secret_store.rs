//! Local store for relay keys and sync tokens. Never synced in plain text.
//!
//! Windows seals the file with DPAPI (bound to this Windows user, the same
//! protection Credential Manager uses). Other platforms keep it in the app's
//! private data folder with owner-only permissions.
// shortcut: no Keychain/Secret Service backend on macOS/Linux (Secret Service needs D-Bus, which the
// AppImage build lacks); add the `keyring` crate per platform if those builds ship to users.

use std::{collections::BTreeMap, path::PathBuf, sync::{Mutex, OnceLock}};

static PATH: OnceLock<PathBuf> = OnceLock::new();
static LOCK: Mutex<()> = Mutex::new(());

pub const CLOUDFLARE_KEY_ID: &str = "cloudflare_turn_key_id";
pub const CLOUDFLARE_API_TOKEN: &str = "cloudflare_turn_api_token";
pub const CUSTOM_RELAY_SECRET: &str = "custom_relay_secret";
pub const TURNIX_API_TOKEN: &str = "turnix_api_token";
pub const METERED_APP: &str = "metered_app";
pub const METERED_API_KEY: &str = "metered_api_key";
pub const SYNC_REFRESH_TOKEN: &str = "sync_refresh_token";
pub const SYNC_UID: &str = "sync_uid";
pub const SYNC_EMAIL: &str = "sync_email";

pub fn init(path: PathBuf) {
    let _ = PATH.set(path);
}

#[cfg(windows)]
fn seal(bytes: &[u8]) -> Result<Vec<u8>, String> {
    crate::presence::protect(bytes, true)
}
#[cfg(windows)]
fn unseal(bytes: &[u8]) -> Result<Vec<u8>, String> {
    crate::presence::protect(bytes, false)
}
#[cfg(not(windows))]
fn seal(bytes: &[u8]) -> Result<Vec<u8>, String> {
    Ok(bytes.to_vec())
}
#[cfg(not(windows))]
fn unseal(bytes: &[u8]) -> Result<Vec<u8>, String> {
    Ok(bytes.to_vec())
}

fn read_all() -> BTreeMap<String, String> {
    PATH.get()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|sealed| unseal(&sealed).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_all(map: &BTreeMap<String, String>) -> Result<(), String> {
    let path = PATH.get().ok_or("Secret store is not ready")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_vec(map).map_err(|e| e.to_string())?;
    let sealed = seal(&json)?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, sealed).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

pub fn get(name: &str) -> Option<String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    read_all().remove(name).filter(|value| !value.is_empty())
}

/// Sets each `(name, value)`; an empty value deletes the entry.
pub fn set_many(entries: &[(&str, &str)]) -> Result<(), String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut map = read_all();
    for (name, value) in entries {
        if value.is_empty() {
            map.remove(*name);
        } else {
            map.insert((*name).to_owned(), (*value).to_owned());
        }
    }
    write_all(&map)
}

pub fn has(name: &str) -> bool {
    get(name).is_some()
}
