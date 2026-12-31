use std::path::{Path, PathBuf};

use futures_util::StreamExt;
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter};

use crate::elevation::{self, HelperOp, OpCall};
use crate::error::{AppError, AppResult};
use crate::{engine_settings, logging, paths, service, service_ops, strategies};

pub const VERSION_URL: &str =
    "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/main/.service/version.txt";
pub const RELEASE_API: &str =
    "https://api.github.com/repos/Flowseal/zapret-discord-youtube/releases/latest";
pub const IPSET_URL: &str = "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/refs/heads/main/.service/ipset-service.txt";
pub const HOSTS_URL: &str =
    "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/refs/heads/main/.service/hosts";

fn http_client() -> AppResult<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .connect_timeout(std::time::Duration::from_secs(10))
        .user_agent("ZapretUI/1.0")
        .build()?)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackVersionInfo {
    pub local_version: Option<String>,
    pub remote_version: Option<String>,
    pub update_available: bool,
}

pub async fn check_pack_version(dir: &Path) -> AppResult<PackVersionInfo> {
    let local_version = engine_settings::local_version(dir);
    let client = http_client()?;
    let remote_version = client
        .get(VERSION_URL)
        .header("Cache-Control", "no-cache")
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?
        .trim()
        .to_string();
    let update_available = match (&local_version, &remote_version) {
        (Some(local), remote) => local != remote,
        (None, _) => true,
    };
    Ok(PackVersionInfo {
        local_version,
        remote_version: Some(remote_version),
        update_available,
    })
}

async fn download_with_progress(
    app: &AppHandle,
    url: &str,
    dest: &Path,
    phase: &str,
) -> AppResult<()> {
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .user_agent("ZapretUI/1.0")
        .build()?;
    let response = client.get(url).send().await?.error_for_status()?;
    let total = response.content_length().unwrap_or(0);
    let mut file = tokio::fs::File::create(dest).await?;
    let mut received = 0u64;
    let mut last_emit = 0u64;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        tokio::io::AsyncWriteExt::write_all(&mut file, &chunk).await?;
        received += chunk.len() as u64;
        if received - last_emit > 256 * 1024 || total == 0 {
            last_emit = received;
            let percent = if total > 0 {
                (received * 100 / total).min(100)
            } else {
                0
            };
            let _ = app.emit(
                "update-progress",
                json!({ "phase": phase, "percent": percent, "received": received, "total": total }),
            );
        }
    }
    tokio::io::AsyncWriteExt::flush(&mut file).await?;
    let _ = app.emit(
        "update-progress",
        json!({ "phase": phase, "percent": 100, "received": received, "total": total }),
    );
    Ok(())
}

fn extract_zip(zip_path: &Path, dest: &Path) -> AppResult<PathBuf> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    std::fs::create_dir_all(dest)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let Some(name) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let out_path = dest.join(&name);
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out = std::fs::File::create(&out_path)?;
            std::io::copy(&mut entry, &mut out)?;
        }
    }
    // Release zips usually contain a single top-level folder.
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dest)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    if entries.len() == 1 && entries[0].is_dir() {
        return Ok(entries.remove(0));
    }
    Ok(dest.to_path_buf())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOutcome {
    pub version: String,
    pub reinstalled_strategy: Option<String>,
}

/// Full pack update: download release zip, unblock, atomically replace files
/// (preserving user lists and settings flags), reinstall the same strategy.
pub async fn update_pack(app: &AppHandle, dir: &Path) -> AppResult<UpdateOutcome> {
    let info = check_pack_version(dir).await?;
    let version = info
        .remote_version
        .clone()
        .unwrap_or_else(|| "latest".into());

    let client = http_client()?;
    let release: serde_json::Value = client
        .get(RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let zip_url = release
        .get("assets")
        .and_then(|a| a.as_array())
        .and_then(|assets| {
            assets.iter().find_map(|asset| {
                let name = asset.get("name")?.as_str()?;
                if name.to_lowercase().ends_with(".zip") {
                    asset
                        .get("browser_download_url")
                        .and_then(|u| u.as_str())
                        .map(|s| s.to_string())
                } else {
                    None
                }
            })
        })
        .or_else(|| {
            release
                .get("zipball_url")
                .and_then(|u| u.as_str())
                .map(|s| s.to_string())
        })
        .ok_or_else(|| AppError::Op("no zip asset in latest release".into()))?;

    let work = paths::app_dir()?.join("update");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let zip_path = work.join("release.zip");
    download_with_progress(app, &zip_url, &zip_path, "download").await?;

    let _ = app.emit("update-progress", json!({ "phase": "extract", "percent": 0 }));
    let staging = extract_zip(&zip_path, &work.join("staging"))?;
    if !staging.join("bin").join("winws2.exe").is_file() || !staging.join("service.bat").is_file() {
        return Err(AppError::Op("downloaded archive is not a valid zapret pack".into()));
    }

    let status = service::query_status()?;
    let strategy = status.strategy.clone();
    let was_installed = status.installed;
    let start = if status.start_type.as_deref() == Some("demand") {
        "demand"
    } else {
        "auto"
    };

    // Preserve user data; keep ipset mode unless it is "loaded".
    let mut preserve = vec![
        "*-user.txt".to_string(),
        "*.enabled".to_string(),
        "ipset-all.txt.backup".to_string(),
    ];
    if engine_settings::read_ipset_mode(dir) != "loaded" {
        preserve.push("ipset-all.txt".to_string());
    }

    let mut ops = vec![
        OpCall::optional(HelperOp::ScStop {
            name: service::SERVICE_NAME.into(),
        }),
        OpCall::optional(HelperOp::Taskkill {
            images: vec!["winws.exe".into(), "winws2.exe".into()],
        }),
        OpCall::new(HelperOp::CopyTree {
            src: staging.to_string_lossy().to_string(),
            dst: dir.to_string_lossy().to_string(),
            preserve,
        }),
        OpCall::new(HelperOp::UnblockTree {
            path: dir.to_string_lossy().to_string(),
        }),
    ];

    let mut reinstalled = None;
    if was_installed {
        if let Some(name) = &strategy {
            let file = format!("{name}.bat");
            let vars = engine_settings::engine_vars(dir)?;
            let parsed = strategies::parse_strategy(&staging, &file, &vars)
                .or_else(|_| strategies::parse_strategy(dir, &file, &vars))?;
            let bin_dir = paths::with_trailing_sep(&dir.join("bin"));
            let bin_path = format!("\"{bin_dir}winws2.exe\" {}", parsed.args_raw);
            ops.push(OpCall::optional(HelperOp::ScDelete {
                name: service::SERVICE_NAME.into(),
            }));
            ops.push(OpCall::new(HelperOp::NetshTimestamps));
            ops.push(OpCall::new(HelperOp::ScCreate {
                name: service::SERVICE_NAME.into(),
                bin_path,
                display_name: "zapret".into(),
                start: start.into(),
                description: "Zapret DPI bypass software".into(),
            }));
            ops.push(OpCall::new(HelperOp::ScStart {
                name: service::SERVICE_NAME.into(),
            }));
            ops.push(OpCall::new(HelperOp::RegWriteSz {
                key: service_ops::REG_KEY.into(),
                value: service::STRATEGY_REG_VALUE.into(),
                data: name.clone(),
            }));
            reinstalled = Some(name.clone());
        }
    }

    let _ = app.emit("update-progress", json!({ "phase": "install", "percent": 0 }));
    elevation::run_transaction(app, ops, 300).await?;
    // Keep Zapret UI's own strategies in sync with the app after the pack
    // files were replaced.
    let _ = strategies::ensure_ui_strategies(dir);
    let _ = std::fs::remove_dir_all(&work);
    let _ = app.emit("update-progress", json!({ "phase": "done", "percent": 100 }));
    logging::info(app, "updater", format!("pack updated to {version}"));

    Ok(UpdateOutcome {
        version,
        reinstalled_strategy: reinstalled,
    })
}

/// Download a fresh zapret pack into the default folder (onboarding).
pub async fn download_pack(app: &AppHandle, dest: &Path) -> AppResult<()> {
    if paths::validate_zapret_path(dest)
        .iter()
        .any(|w| w.code == "cyrillic" || w.code == "onedrive")
    {
        return Err(AppError::BadZapretDir(dest.to_string_lossy().to_string()));
    }
    let client = http_client()?;
    let release: serde_json::Value = client
        .get(RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let zip_url = release
        .get("assets")
        .and_then(|a| a.as_array())
        .and_then(|assets| {
            assets.iter().find_map(|asset| {
                let name = asset.get("name")?.as_str()?;
                if name.to_lowercase().ends_with(".zip") {
                    asset
                        .get("browser_download_url")
                        .and_then(|u| u.as_str())
                        .map(|s| s.to_string())
                } else {
                    None
                }
            })
        })
        .or_else(|| {
            release
                .get("zipball_url")
                .and_then(|u| u.as_str())
                .map(|s| s.to_string())
        })
        .ok_or_else(|| AppError::Op("no zip asset in latest release".into()))?;

    let work = paths::app_dir()?.join("download");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let zip_path = work.join("release.zip");
    download_with_progress(app, &zip_url, &zip_path, "download").await?;
    let _ = app.emit("update-progress", json!({ "phase": "extract", "percent": 0 }));
    let staging = extract_zip(&zip_path, &work.join("staging"))?;
    if !staging.join("bin").join("winws2.exe").is_file() {
        return Err(AppError::Op("downloaded archive is not a valid zapret pack".into()));
    }
    std::fs::create_dir_all(dest)?;
    copy_dir_all(&staging, dest)?;
    let _ = std::fs::remove_dir_all(&work);

    // Remove Mark-of-the-Web from downloaded files (elevated helper).
    let ops = vec![OpCall::new(HelperOp::UnblockTree {
        path: dest.to_string_lossy().to_string(),
    })];
    elevation::run_transaction(app, ops, 180).await?;
    let _ = engine_settings::ensure_user_lists(dest);
    let _ = strategies::ensure_ui_strategies(dest);
    let _ = app.emit("update-progress", json!({ "phase": "done", "percent": 100 }));
    Ok(())
}

fn copy_dir_all(src: &Path, dst: &Path) -> AppResult<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_all(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

pub async fn update_ipset(app: &AppHandle, dir: &Path) -> AppResult<()> {
    let client = http_client()?;
    let text = client
        .get(IPSET_URL)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let list_file = dir.join("lists").join("ipset-all.txt");
    match std::fs::write(&list_file, &text) {
        Ok(_) => {}
        Err(_) => {
            let ops = vec![OpCall::new(HelperOp::WriteFile {
                path: list_file.to_string_lossy().to_string(),
                content: text,
            })];
            elevation::run_transaction(app, ops, 60).await?;
        }
    }
    logging::info(app, "updater", "ipset-all.txt updated");
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostsDiff {
    pub current: String,
    pub remote: String,
    pub needs_update: bool,
}

pub async fn fetch_hosts_diff() -> AppResult<HostsDiff> {
    let client = http_client()?;
    let remote = client
        .get(format!("{HOSTS_URL}?t={}", rand::random::<u32>()))
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let current = tokio::fs::read_to_string(paths::hosts_path())
        .await
        .unwrap_or_default();
    let first_line = remote.lines().next().unwrap_or("");
    let last_line = remote.lines().last().unwrap_or("");
    let needs_update = (!first_line.is_empty() && !current.contains(first_line))
        || (!last_line.is_empty() && !current.contains(last_line));
    Ok(HostsDiff {
        current,
        remote,
        needs_update,
    })
}

pub async fn apply_hosts(app: &AppHandle, content: &str) -> AppResult<()> {
    let ops = vec![OpCall::new(HelperOp::WriteFile {
        path: paths::hosts_path().to_string_lossy().to_string(),
        content: content.to_string(),
    })];
    elevation::run_transaction(app, ops, 60).await?;
    logging::info(app, "updater", "hosts file applied");
    Ok(())
}
