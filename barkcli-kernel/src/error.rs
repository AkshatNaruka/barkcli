use thiserror::Error;

#[derive(Debug, Error)]
pub enum KernelError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("unknown event kind '{kind}' v{ver} (not ignorable)")]
    UnknownKind { kind: String, ver: u32 },
    #[error("log format generation {found} is newer than this build supports ({supported})")]
    FormatTooNew { found: u32, supported: u32 },
    #[error("bundled sqlite {found} is older than required {required}")]
    SqliteTooOld { found: String, required: String },
    #[error("event log '{0}' is locked by another writer")]
    Locked(String),
    #[error("append failed: {0}")]
    Write(String),
    #[error("log writer has stopped")]
    WriterStopped,
    #[error("'{0}' is already registered")]
    AlreadyRegistered(String),
    #[error("plugin: {0}")]
    Plugin(String),
}

pub type Result<T> = std::result::Result<T, KernelError>;
