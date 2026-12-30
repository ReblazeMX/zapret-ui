use std::path::{Path, PathBuf};

use crate::error::{AppError, AppResult};

pub fn local_appdata() -> PathBuf {
    std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
}

pub fn app_dir() -> AppResult<PathBuf> {
    let dir = local_appdata().join("ZapretUI");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn logs_dir() -> AppResult<PathBuf> {
    let dir = app_dir()?.join("logs");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn config_path() -> AppResult<PathBuf> {
    Ok(app_dir()?.join("config.json"))
}

pub fn test_cache_path() -> AppResult<PathBuf> {
    Ok(app_dir()?.join("test-cache.json"))
}

pub fn helper_tmp_root() -> AppResult<PathBuf> {
    let dir = std::env::temp_dir().join("zapret-ui-helper");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn default_zapret_dir() -> PathBuf {
    local_appdata().join("ZapretUI").join("zapret")
}

pub fn hosts_path() -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    Path::new(&root)
        .join("System32")
        .join("drivers")
        .join("etc")
        .join("hosts")
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathWarning {
    pub code: String,
    pub detail: String,
}

pub fn validate_zapret_path(path: &Path) -> Vec<PathWarning> {
    let mut warnings = Vec::new();
    let s = path.to_string_lossy();
    if s.chars().any(|c| ('\u{0430}'..='\u{044F}').contains(&c)
        || ('\u{0410}'..='\u{042F}').contains(&c)
        || c == '\u{0451}'
        || c == '\u{0401}')
    {
        warnings.push(PathWarning {
            code: "cyrillic".into(),
            detail: s.to_string(),
        });
    } else if !s.is_ascii() {
        warnings.push(PathWarning {
            code: "nonAscii".into(),
            detail: s.to_string(),
        });
    }
    if let Ok(onedrive) = std::env::var("OneDrive") {
        if !onedrive.is_empty()
            && s.to_lowercase()
                .starts_with(&onedrive.to_lowercase())
        {
            warnings.push(PathWarning {
                code: "onedrive".into(),
                detail: s.to_string(),
            });
        }
    }
    warnings
}

pub fn is_valid_zapret_dir(path: &Path) -> bool {
    path.join("bin").join("winws2.exe").is_file() && path.join("service.bat").is_file()
}

pub fn require_zapret_dir(dir: &Option<String>) -> AppResult<PathBuf> {
    let raw = dir.as_deref().ok_or(AppError::NoZapretDir)?;
    let path = PathBuf::from(raw);
    if !is_valid_zapret_dir(&path) {
        return Err(AppError::BadZapretDir(raw.to_string()));
    }
    Ok(path)
}

pub fn with_trailing_sep(path: &Path) -> String {
    let mut s = path.to_string_lossy().to_string();
    if !s.ends_with('\\') {
        s.push('\\');
    }
    s
}
