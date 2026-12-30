use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Network error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("Tauri error: {0}")]
    Tauri(#[from] tauri::Error),
    #[error("Administrator rights were declined (UAC code {0})")]
    ElevationDenied(i32),
    #[error("Privileged helper did not respond within {0}s")]
    HelperTimeout(u64),
    #[error("Operation failed: {0}")]
    Op(String),
    #[error("Zapret folder is not configured")]
    NoZapretDir,
    #[error("Invalid zapret folder: {0}")]
    BadZapretDir(String),
    #[error("Strategy not found: {0}")]
    StrategyNotFound(String),
    #[error("Strategy parse error: {0}")]
    Parse(String),
    #[error("Service error: {0}")]
    Service(String),
    #[error("Another operation is already in progress")]
    Busy,
    #[error("Operation cancelled")]
    Cancelled,
    #[error("{0}")]
    #[allow(dead_code)]
    Other(String),
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            AppError::Io(_) => "io",
            AppError::Json(_) => "json",
            AppError::Http(_) => "network",
            AppError::Zip(_) => "archive",
            AppError::Tauri(_) => "tauri",
            AppError::ElevationDenied(_) => "uacDenied",
            AppError::HelperTimeout(_) => "helperTimeout",
            AppError::Op(_) => "op",
            AppError::NoZapretDir => "noZapretDir",
            AppError::BadZapretDir(_) => "badZapretDir",
            AppError::StrategyNotFound(_) => "strategyNotFound",
            AppError::Parse(_) => "parse",
            AppError::Service(_) => "service",
            AppError::Busy => "busy",
            AppError::Cancelled => "cancelled",
            AppError::Other(_) => "other",
        }
    }
}

impl Serialize for AppError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut s = serializer.serialize_struct("AppError", 2)?;
        s.serialize_field("code", self.code())?;
        s.serialize_field("message", &self.to_string())?;
        s.end()
    }
}

pub type AppResult<T> = Result<T, AppError>;
