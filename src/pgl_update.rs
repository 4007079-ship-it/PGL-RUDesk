// PGL-RUDesk: silent updates from the project's GitHub release (Windows installer/MSI, Linux .deb).
// Turned on and off by the "allow-auto-update" option.
use base::config::keys;
#[cfg(target_os = "linux")]
use hbb_common::tokio;
use hbb_common::{bail, config::Config, log, ResultType};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    process::Command,
    sync::Once,
    time::Duration,
};

const RELEASE_API: &str =
    "https://api.github.com/repos/4007079-ship-it/PGL-RUDesk/releases/tags/pgl-rudesk";
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(120);
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 3600);
const RETRY_INTERVAL: Duration = Duration::from_secs(30 * 60);
// The release assets of the running build are uploaded some hours after it is compiled, so an
// asset updated within this window after the build time is taken to be this build.
const OWN_BUILD_WINDOW_SECS: i64 = 12 * 3600;
const STATE_FILE: &str = "pgl_update_digest";
// Set by the "Check for updates" button; a new value makes the updater check at once.
const REQUEST_OPTION: &str = "pgl-update-now";
const REQUEST_POLL: Duration = Duration::from_secs(15);
const BUSY_POLL: Duration = Duration::from_secs(60);
const DOWNLOAD_DIR: &str = "pgl_update";

#[derive(serde::Deserialize)]
struct Release {
    assets: Vec<Asset>,
}

#[derive(serde::Deserialize)]
struct Asset {
    name: String,
    #[serde(default)]
    digest: String,
    updated_at: String,
    browser_download_url: String,
}

pub fn start() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("pgl-update".into())
            .spawn(|| {
                std::thread::sleep(FIRST_CHECK_DELAY);
                let mut requested = Config::get_option(REQUEST_OPTION);
                let mut forced = false;
                loop {
                    let wait = match check(forced) {
                        Ok(true) => {
                            forced = false;
                            CHECK_INTERVAL
                        }
                        Ok(false) if forced => BUSY_POLL,
                        Ok(false) => RETRY_INTERVAL,
                        Err(e) => {
                            log::warn!("pgl-update: {}", e);
                            forced = false;
                            RETRY_INTERVAL
                        }
                    };
                    forced |= wait_for_request(wait, &mut requested);
                }
            });
        if let Err(e) = spawned {
            log::error!("pgl-update: failed to start: {}", e);
        }
    });
}

/// Sleeps for `wait`, returning early with true when the button was pressed.
fn wait_for_request(wait: Duration, last: &mut String) -> bool {
    let mut slept = Duration::ZERO;
    while slept < wait {
        std::thread::sleep(REQUEST_POLL);
        slept += REQUEST_POLL;
        let value = Config::get_option(REQUEST_OPTION);
        if value != *last {
            *last = value;
            if !last.is_empty() {
                log::info!("pgl-update: check requested from the settings");
                return true;
            }
        }
    }
    false
}

/// Ok(false): an update is waiting for the active sessions to end.
/// `forced`: the user asked for it, so the auto-update switch does not apply.
fn check(forced: bool) -> ResultType<bool> {
    if !forced && !Config::get_bool_option(keys::OPTION_ALLOW_AUTO_UPDATE) {
        return Ok(true);
    }
    let Some(name) = asset_name() else {
        return Ok(true);
    };
    let client = reqwest::blocking::Client::builder()
        .use_rustls_tls()
        .user_agent("PGL-RUDesk")
        .timeout(Duration::from_secs(900))
        .build()?;
    let release: Release = client.get(RELEASE_API).send()?.error_for_status()?.json()?;
    let Some(asset) = release.assets.into_iter().find(|a| a.name == name) else {
        bail!("release has no {}", name);
    };
    let Some(sha) = asset.digest.strip_prefix("sha256:") else {
        bail!("{} has no sha256 digest", name);
    };
    let state = Config::path(STATE_FILE);
    if std::fs::read_to_string(&state).unwrap_or_default().trim() == sha {
        return Ok(true);
    }
    let updated = chrono::DateTime::parse_from_rfc3339(&asset.updated_at)?.timestamp();
    if updated <= build_time() + OWN_BUILD_WINDOW_SECS {
        std::fs::write(&state, sha)?;
        return Ok(true);
    }
    if !is_idle() {
        return Ok(false);
    }
    let bytes = client
        .get(&asset.browser_download_url)
        .send()?
        .error_for_status()?
        .bytes()?;
    if format!("{:x}", Sha256::digest(&bytes)) != sha {
        bail!("checksum mismatch for {}", name);
    }
    let dir = Config::path(DOWNLOAD_DIR);
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(&name);
    std::fs::write(&file, &bytes)?;
    if !is_idle() {
        return Ok(false);
    }
    log::info!("pgl-update: installing {} ({})", name, asset.updated_at);
    std::fs::write(&state, sha)?;
    if let Err(e) = install(&file) {
        std::fs::remove_file(&state).ok();
        return Err(e);
    }
    Ok(true)
}

fn build_time() -> i64 {
    option_env!("PGL_BUILD_TIME")
        .and_then(|t| t.parse().ok())
        .unwrap_or(0)
}

#[cfg(windows)]
fn is_msi() -> bool {
    crate::platform::is_msi_installed().unwrap_or(false)
}

#[cfg(windows)]
fn asset_name() -> Option<String> {
    let ext = if is_msi() { "msi" } else { "exe" };
    Some(format!("PGL-RUDesk-{}.{}", std::env::consts::ARCH, ext))
}

#[cfg(target_os = "linux")]
fn asset_name() -> Option<String> {
    let out = Command::new("dpkg-query")
        .args(["-W", "-f=${Status}", "pgl-rudesk"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .contains("install ok installed")
        .then(|| format!("PGL-RUDesk-{}.deb", std::env::consts::ARCH))
}

#[cfg(windows)]
fn is_idle() -> bool {
    crate::updater::has_no_active_conns()
}

#[cfg(target_os = "linux")]
fn is_idle() -> bool {
    match controlled_session_count() {
        Ok(n) => n == 0,
        Err(e) => {
            log::warn!("pgl-update: cannot query sessions: {}", e);
            false
        }
    }
}

#[cfg(target_os = "linux")]
#[tokio::main(flavor = "current_thread")]
async fn controlled_session_count() -> ResultType<usize> {
    use crate::ipc::Data;
    let uid = crate::platform::get_active_userid().parse().unwrap_or(0);
    let mut conn = crate::ipc::connect_for_uid(1000, uid, "").await?;
    conn.send(&Data::ControlledSessionCount(0)).await?;
    match conn.next_timeout(1000).await? {
        Some(Data::ControlledSessionCount(n)) => Ok(n),
        _ => bail!("unexpected reply"),
    }
}

#[cfg(windows)]
fn install(file: &Path) -> ResultType<()> {
    use std::os::windows::process::CommandExt;
    let path = file.to_string_lossy();
    let cmd = if is_msi() {
        format!("msiexec /i \"{}\" /qn /norestart", path)
    } else {
        format!("\"{}\" --silent-install", path)
    };
    // Started through WMI so the installer is not a child of this process, which it stops.
    let ps = format!(
        "$r = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{{CommandLine='{}'}}; exit $r.ReturnValue",
        cmd.replace('\'', "''")
    );
    let status = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
        .creation_flags(0x08000000)
        .status()?;
    if !status.success() {
        bail!("failed to start the installer: {}", status);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn install(file: &Path) -> ResultType<()> {
    // A transient unit outlives this service, which dpkg restarts.
    let unit = format!("pgl-rudesk-update-{}", chrono::Utc::now().timestamp());
    let status = Command::new("systemd-run")
        .args(["--unit", &unit, "--collect", "dpkg", "-i"])
        .arg(file)
        .status()?;
    if !status.success() {
        bail!("systemd-run failed: {}", status);
    }
    Ok(())
}
