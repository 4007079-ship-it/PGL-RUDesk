// PGL-RUDesk: "Check for updates" button. Looks up the release asset for this platform and
// tells the UI whether it is newer than the running build; installing is left to the
// background updater (Windows, Linux .deb) or to the user (macOS, Android).
use hbb_common::ResultType;
use serde_json::json;
use std::time::Duration;

const RELEASE_API: &str =
    "https://api.github.com/repos/4007079-ship-it/PGL-RUDesk/releases/tags/pgl-rudesk";
// Same rule as the background updater: an asset uploaded within this window after the build
// time is this build.
const OWN_BUILD_WINDOW_SECS: i64 = 12 * 3600;

#[derive(serde::Deserialize)]
struct Release {
    assets: Vec<Asset>,
}

#[derive(serde::Deserialize)]
struct Asset {
    name: String,
    updated_at: String,
    browser_download_url: String,
}

fn build_time() -> i64 {
    option_env!("PGL_BUILD_TIME")
        .and_then(|t| t.parse().ok())
        .unwrap_or(0)
}

// (asset name, installed silently by the background updater)
fn asset() -> Option<(String, bool)> {
    let arch = std::env::consts::ARCH;
    #[cfg(target_os = "windows")]
    {
        let msi = crate::platform::is_msi_installed().unwrap_or(false);
        let ext = if msi { "msi" } else { "exe" };
        return Some((
            format!("PGL-RUDesk-{arch}.{ext}"),
            crate::platform::is_installed(),
        ));
    }
    #[cfg(target_os = "linux")]
    {
        let deb = std::process::Command::new("dpkg-query")
            .args(["-W", "-f=${Status}", "pgl-rudesk"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains("install ok installed"))
            .unwrap_or(false);
        return Some((format!("PGL-RUDesk-{arch}.deb"), deb));
    }
    #[cfg(target_os = "macos")]
    {
        return Some((format!("PGL-RUDesk-{arch}.dmg"), false));
    }
    #[cfg(target_os = "android")]
    {
        let _ = arch;
        return Some(("PGL-RUDesk-universal.apk".to_owned(), false));
    }
    #[allow(unreachable_code)]
    None
}

fn latest(name: &str) -> ResultType<(i64, String)> {
    let client = reqwest::blocking::Client::builder()
        .use_rustls_tls()
        .user_agent("PGL-RUDesk")
        .timeout(Duration::from_secs(20))
        .build()?;
    let release: Release = client.get(RELEASE_API).send()?.error_for_status()?.json()?;
    let Some(a) = release.assets.into_iter().find(|a| a.name == name) else {
        hbb_common::bail!("no {} in the release", name);
    };
    let updated = chrono::DateTime::parse_from_rfc3339(&a.updated_at)?.timestamp();
    Ok((updated, a.browser_download_url))
}

pub fn check() -> String {
    let build = build_time();
    let Some((name, silent)) = asset() else {
        return json!({"ok": false, "build": build, "error": "unsupported"}).to_string();
    };
    match latest(&name) {
        Ok((updated, url)) => json!({
            "ok": true,
            "build": build,
            "latest": updated,
            "available": updated > build + OWN_BUILD_WINDOW_SECS,
            "silent": silent,
            "url": url,
        })
        .to_string(),
        Err(e) => json!({"ok": false, "build": build, "error": e.to_string()}).to_string(),
    }
}
