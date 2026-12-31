//! Stable releases only. The renderer never supplies a URL, a signature or a key.
use crate::window_auth::require_main_window;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tauri::{Manager, Runtime, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use tauri_plugin_updater::UpdaterExt;

const LATEST: &str = "https://api.github.com/repos/ArdenZC/Fylura/releases/latest";
const DOWNLOADS: &str = "https://github.com/ArdenZC/Fylura/releases/download/";
const METADATA_LIMIT: usize = 512 * 1024;
const FAILED: &str = "update_check_failed";
const INVALID: &str = "update_invalid_release";
const DISABLED: &str = "update_unavailable";
static INSTALL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub fn public_key() -> &'static str {
    option_env!("FYLURA_UPDATER_PUBLIC_KEY")
        .unwrap_or_default()
        .trim()
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

impl Release {
    fn stable_version(&self) -> Result<Version, &'static str> {
        let tag = self.tag_name.strip_prefix('v').unwrap_or(&self.tag_name);
        let version = Version::parse(tag).map_err(|_| INVALID)?;
        if self.draft || self.prerelease || !version.pre.is_empty() || !version.build.is_empty() {
            return Err(INVALID);
        }
        Ok(version)
    }
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    // No published stable release is distinct from a current installation.
    latest: Option<String>,
    available: bool,
    installable: bool,
}

fn status(
    current: &Version,
    latest: Option<&Release>,
    configured: bool,
) -> Result<UpdateStatus, &'static str> {
    let version = latest.map(Release::stable_version).transpose()?;
    let available = version
        .as_ref()
        .is_some_and(|v| v.cmp_precedence(current).is_gt());
    Ok(UpdateStatus {
        latest: version.map(|v| v.to_string()),
        available,
        installable: available && configured,
    })
}

async fn metadata<T: serde::de::DeserializeOwned>(url: &str) -> Result<Option<T>, &'static str> {
    if cfg!(feature = "native-qa") {
        return Err(DISABLED);
    }
    let client = reqwest::Client::builder()
        .user_agent("Fylura-Desktop")
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 5
                && attempt.url().scheme() == "https"
                && matches!(
                    attempt.url().host_str(),
                    Some(
                        "github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                    )
                )
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|_| FAILED)?;
    let mut response = client.get(url).send().await.map_err(|_| FAILED)?;
    if url == LATEST && response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(FAILED);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| FAILED)? {
        if chunk.len() > METADATA_LIMIT - bytes.len() {
            return Err(INVALID);
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| INVALID)
}

fn valid_asset(url: &url::Url, release: &str) -> bool {
    let prefix = format!("{DOWNLOADS}{release}/");
    url.as_str().strip_prefix(&prefix).is_some_and(|name| {
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    })
}

#[tauri::command]
pub async fn check_app_update<R: Runtime>(
    window: WebviewWindow<R>,
) -> Result<UpdateStatus, String> {
    require_main_window(&window)?;
    let release = metadata::<Release>(LATEST).await?;
    Ok(status(
        &window.package_info().version,
        release.as_ref(),
        !public_key().is_empty(),
    )?)
}

#[tauri::command]
pub async fn install_app_update<R: Runtime>(
    window: WebviewWindow<R>,
    version: String,
    chinese: bool,
) -> Result<bool, String> {
    require_main_window(&window)?;
    if public_key().is_empty() || cfg!(feature = "native-qa") {
        return Err(DISABLED.into());
    }
    let _guard = INSTALL.try_lock().map_err(|_| "update_in_progress")?;
    let release = metadata::<Release>(LATEST).await?.ok_or(INVALID)?;
    let current = status(&window.package_info().version, Some(&release), true)?;
    if !current.installable || current.latest.as_deref() != Some(version.as_str()) {
        return Err(INVALID.into());
    }
    let manifest = format!("{DOWNLOADS}{}/latest.json", release.tag_name);
    let raw = metadata(&manifest).await?.ok_or(INVALID)?;
    // restore_update additionally requires the signed version to match the manifest.
    let update = window
        .app_handle()
        .updater_builder()
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|_| INVALID)?
        .restore_update(raw)
        .map_err(|_| INVALID)?
        .ok_or(INVALID)?;
    if update.version != version
        || update.signature.trim().is_empty()
        || !valid_asset(&update.download_url, &release.tag_name)
    {
        return Err(INVALID.into());
    }
    let message = if chinese {
        format!("下载并安装 Fylura {version}？应用将重启。请先完成正在进行的文件操作并保存更改。")
    } else {
        format!("Download and install Fylura {version}? The app will restart. Finish file operations and save your work first.")
    };
    let owner = window.clone();
    let confirmed = tauri::async_runtime::spawn_blocking(move || {
        owner
            .dialog()
            .message(message)
            .title("Fylura")
            .parent(&owner)
            .buttons(MessageDialogButtons::OkCancel)
            .blocking_show()
    })
    .await
    .map_err(|_| DISABLED)?;
    if !confirmed {
        return Ok(false);
    }
    // Download and verify before stopping any owners. A task can start
    // during confirmation or download, so reserve immediately before install.
    let bytes = update
        .download(|_, _| {}, || {})
        .await
        .map_err(|_| "update_install_failed")?;
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let intent = app.state::<crate::exit_intent::ExitIntentState>();
        if let Err(error) = intent.reserve_shutdown(true) {
            if error == "file_operations_active" {
                let message = if chinese {
                    "请先完成或取消正在进行的文件任务，再安装更新。"
                } else {
                    "Finish or cancel file tasks before installing the update."
                };
                app.dialog().message(message).title("Fylura").show(|_| {});
                return Ok(false);
            }
            return Err(error);
        }
        if let Err(error) = crate::app_control::shutdown_resident_owners(&app) {
            intent.finish_shutdown(false);
            return Err(error);
        }
        // Windows can terminate the process inside install(). Other targets
        // must restart explicitly. A failed launch also needs a fresh runtime
        // because the resident workers have already been joined.
        let installed = update.install(bytes).is_ok();
        if !installed {
            let message = if chinese {
                "安装失败。Fylura 将重新启动。"
            } else {
                "Installation failed. Fylura will restart."
            };
            app.dialog()
                .message(message)
                .title("Fylura")
                .blocking_show();
        }
        intent.finish_shutdown(true);
        app.request_restart();
        Ok(installed)
    })
    .await
    .map_err(|_| "update_install_failed")?
}

#[cfg(test)]
mod tests {
    use super::*;
    fn release(tag: &str) -> Release {
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
        }
    }

    #[test]
    fn only_a_newer_stable_release_is_eligible_and_requires_a_key() {
        let v = Version::new(1, 2, 0);
        assert_eq!(status(&v, None, true).unwrap().latest, None);
        for tag in ["v1.2.0", "1.1.9"] {
            assert!(!status(&v, Some(&release(tag)), true).unwrap().available);
        }
        let newer = release("v1.10.0");
        let unsigned = status(&v, Some(&newer), false).unwrap();
        assert!(unsigned.available && !unsigned.installable);
        assert!(status(&v, Some(&newer), true).unwrap().installable);
        for tag in ["v2.0.0-beta.1", "v1.3.0/other", "v2.0.0+test"] {
            assert!(status(&v, Some(&release(tag)), true).is_err());
        }
        assert!(Release {
            draft: true,
            ..release("2.0.0")
        }
        .stable_version()
        .is_err());
        assert!(Release {
            prerelease: true,
            ..release("2.0.0")
        }
        .stable_version()
        .is_err());
    }

    #[test]
    fn package_must_be_an_asset_of_that_exact_release() {
        let ok = |s: &str| valid_asset(&s.parse().unwrap(), "v2.0.0");
        assert!(ok(&format!("{DOWNLOADS}v2.0.0/Fylura_2.0.0_x64-setup.exe")));
        assert!(ok(&format!("{DOWNLOADS}v2.0.0/Fylura.app.tar.gz")));
        for path in [
            "v1.0.0/a",
            "v2.0.0/",
            "v2.0.0/a?url=b",
            "v2.0.0/a/b",
            "v2.0.0/a%2fb",
        ] {
            assert!(!ok(&format!("{DOWNLOADS}{path}")));
        }
        assert!(!ok(
            "https://example.org/ArdenZC/Fylura/releases/download/v2.0.0/a"
        ));
    }
}
