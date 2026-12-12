//! Keeps VmaX up to date from its own GitHub releases.
//!
//! Windows downloads the new VmaX.exe, checks it against the SHA-256 GitHub publishes for
//! the file, and swaps it in for the next start. Android and Linux cannot replace
//! themselves, so there the UI links to the download page.
// shortcut: trusts HTTPS and the GitHub account, like a manual download; add a release
// signature (or Authenticode) to survive a stolen GitHub account.

use semver::Version;
use serde::{Deserialize, Serialize};
use std::{path::{Path, PathBuf}, time::Duration};
use tauri::{AppHandle, State};
use tokio::sync::Mutex;

use crate::commands::AppState;

const LATEST: &str = "https://api.github.com/repos/VibeXme/VmaX/releases/latest";
const DOWNLOADS: &str = "https://github.com/VibeXme/VmaX/releases/download/";
const MAX_BYTES: usize = 500 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct Update {
    version: String,
    /// The new version is in place and starts after a restart.
    ready: bool,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Clone, Deserialize)]
struct Asset {
    name: String,
    size: usize,
    digest: Option<String>,
    browser_download_url: String,
}

/// The update already swapped in during this run, and the program to start for it.
static INSTALLED: Mutex<Option<(Update, PathBuf)>> = Mutex::const_new(None);

fn newer(tag: &str, current: &Version) -> Option<Version> {
    Version::parse(tag.trim_start_matches('v')).ok().filter(|latest| latest > current)
}

fn verify(asset: &Asset, bytes: &[u8]) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let expected = asset.digest.as_deref().and_then(|digest| digest.strip_prefix("sha256:"));
    let actual = format!("{:x}", Sha256::digest(bytes));
    if bytes.len() == asset.size && expected.is_some_and(|expected| expected.eq_ignore_ascii_case(&actual)) {
        Ok(())
    } else {
        Err("The downloaded update is damaged or was changed, so it was not used.".into())
    }
}

/// Windows lets a running program be renamed but not overwritten, so the old one steps aside.
fn swap_in(program: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let (new, old) = (program.with_extension("vmax-new"), program.with_extension("vmax-old"));
    std::fs::write(&new, bytes)?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(program, &old)?;
    std::fs::rename(&new, program).inspect_err(|_| {
        let _ = std::fs::rename(&old, program);
    })
}

async fn latest(client: &reqwest::Client) -> Result<Release, String> {
    client.get(LATEST).timeout(Duration::from_secs(20)).send().await
        .and_then(reqwest::Response::error_for_status).map_err(|error| error.to_string())?
        .json().await.map_err(|error| error.to_string())
}

/// Stops as soon as a session starts: streaming needs the bandwidth.
async fn download<T>(client: &reqwest::Client, asset: &Asset, session: &Mutex<Option<T>>) -> Result<Vec<u8>, String> {
    if !asset.browser_download_url.starts_with(DOWNLOADS) || asset.size > MAX_BYTES {
        return Err("The update has an unexpected address or size.".into());
    }
    let mut response = client.get(&asset.browser_download_url).send().await
        .and_then(reqwest::Response::error_for_status).map_err(|error| error.to_string())?;
    let mut bytes = Vec::with_capacity(asset.size);
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if session.lock().await.is_some() {
            return Err("A session started, so the update waits.".into());
        }
        bytes.extend_from_slice(&chunk);
        if bytes.len() > asset.size {
            break;
        }
    }
    verify(asset, &bytes)?;
    Ok(bytes)
}

fn client() -> Result<reqwest::Client, String> {
    crate::turn_relay::https()
        .user_agent("VmaX")
        .https_only(true)
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| error.to_string())
}

/// Looks for a newer release and, on Windows, puts it in place. None when up to date.
#[tauri::command]
pub async fn check_for_update(app: AppHandle, state: State<'_, AppState>) -> Result<Option<Update>, String> {
    let mut installed = INSTALLED.lock().await;
    if let Some((update, _)) = installed.as_ref() {
        return Ok(Some(update.clone()));
    }
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let replaceable = cfg!(windows) && !cfg!(debug_assertions);
    if replaceable {
        let _ = std::fs::remove_file(program.with_extension("vmax-old"));
    }
    let client = client()?;
    let release = latest(&client).await?;
    let Some(version) = newer(&release.tag_name, &app.package_info().version) else {
        return Ok(None);
    };
    let mut update = Update { version: version.to_string(), ready: false };
    if replaceable && let Some(asset) = release.assets.iter().find(|asset| asset.name == "VmaX.exe") {
        let bytes = download(&client, asset, &state.active_tx).await?;
        match swap_in(&program, &bytes) {
            Ok(()) => {
                update.ready = true;
                *installed = Some((update.clone(), program));
            }
            // A read-only folder: the UI offers the download page instead.
            Err(error) => tracing::warn!(%error, "could not replace VmaX with the update"),
        }
    }
    Ok(Some(update))
}

/// Starts the version `check_for_update` put in place and closes this one.
#[tauri::command]
pub async fn restart_to_update(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let _lifecycle = state.session_lifecycle.lock().await;
    if state.active_tx.lock().await.is_some() {
        return Err("End the current session before updating VmaX.".into());
    }
    let installed = INSTALLED.lock().await;
    let (_, program) = installed.as_ref().ok_or("No update is ready.")?;
    // main.rs waits for this process to exit; an administrator VmaX stays one without a new prompt.
    std::process::Command::new(program)
        .arg(format!("--wait-for-vmax={}", std::process::id()))
        .spawn()
        .map_err(|error| format!("Could not start the new version: {error}"))?;
    app.exit(0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_higher_version_is_an_update() {
        let current = Version::new(6, 2, 10);
        assert_eq!(newer("v6.3.0", &current), Some(Version::new(6, 3, 0)));
        for tag in ["v6.2.10", "v6.2.9", "nonsense", ""] {
            assert_eq!(newer(tag, &current), None, "{tag}");
        }
    }

    #[test]
    fn a_changed_or_unverifiable_file_is_refused() {
        let asset = |digest: Option<&str>| Asset {
            name: "VmaX.exe".into(),
            size: 3,
            digest: digest.map(str::to_owned),
            browser_download_url: DOWNLOADS.into(),
        };
        let abc = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify(&asset(Some(abc)), b"abc").is_ok());
        assert!(verify(&asset(Some(abc)), b"abd").is_err());
        assert!(verify(&asset(Some(abc)), b"abcd").is_err());
        assert!(verify(&asset(None), b"abc").is_err());
    }

    /// The real thing: downloads the published VmaX.exe and swaps it in for a running program.
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "downloads the latest release from GitHub"]
    async fn replaces_a_running_program_with_the_published_release() {
        crate::signaling::ensure_rustls_provider();
        let dir = std::env::temp_dir().join(format!("vmax-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("VmaX.exe");
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &program).unwrap();
        let mut running = std::process::Command::new(&program).args(["-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null()).spawn().unwrap();

        let client = client().unwrap();
        let release = latest(&client).await.unwrap();
        let asset = release.assets.iter().find(|asset| asset.name == "VmaX.exe").unwrap();
        assert!(download(&client, asset, &Mutex::new(Some(()))).await.is_err(), "a session stops the download");
        let bytes = download(&client, asset, &Mutex::new(None::<()>)).await.unwrap();
        swap_in(&program, &bytes).unwrap();

        assert!(running.try_wait().unwrap().is_none(), "the old program keeps running");
        verify(asset, &std::fs::read(&program).unwrap()).unwrap();
        running.kill().unwrap();
        running.wait().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
