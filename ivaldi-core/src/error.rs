use std::path::PathBuf;
use thiserror::Error;

/// Core error types for ivaldi-core.
///
/// These focus on machine-readable categories that help agents
/// decide on recovery strategies.
#[derive(Error, Debug)]
pub enum IvaldiError {
    #[error("File not found: {0}")]
    FileNotFound(PathBuf),

    #[error("Permission denied: {0}")]
    PermissionDenied(PathBuf),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("Git error: {0}")]
    Git(#[from] git2::Error),

    #[cfg(target_os = "linux")]
    #[error("Systemd error: {0}")]
    Systemd(String),

    #[error("Invalid argument: {0}")]
    InvalidArgument(String),

    #[error("Session error: {0}")]
    Session(String),

    #[error("Refactoring error: {0}")]
    Refactoring(String),

    #[error("Journal error: {0}")]
    Journal(String),

    #[error("Undo error: {0}")]
    Undo(String),

    #[error("Query error: {0}")]
    Query(String),

    #[error("Regex error: {0}")]
    Regex(String),

    #[error("Binary file detected: {0}")]
    BinaryDetected(PathBuf),

    #[error("File too large: {0}")]
    FileTooLarge(PathBuf),

    #[error("Write collision: {0}")]
    WriteCollision(String),

    /// A path resolved outside the ceiling (`IVALDI_ROOT`, else the project
    /// root). Distinct from "not found" on purpose: the file may well exist —
    /// ivaldi refuses to touch it, and the agent must not retry elsewhere.
    #[error("Outside root: {0}")]
    OutsideRoot(String),

    /// A Cedar `forbid` rule (or a policy engine that could not evaluate,
    /// failing closed) refused the call. Its own code so an agent can tell
    /// "the operator forbade this" from a crash: the gate used to wrap the
    /// refusal in `Internal`, and the wire said `internal_error`.
    #[error("Refused by policy: {0}")]
    PolicyDenied(String),

    #[error("Internal error: {0}")]
    Internal(String),
}

impl IvaldiError {
    pub fn code(&self) -> &str {
        match self {
            IvaldiError::FileNotFound(_) => "file_not_found",
            IvaldiError::PermissionDenied(_) => "permission_denied",
            IvaldiError::BinaryDetected(_) => "binary_detected",
            IvaldiError::FileTooLarge(_) => "file_too_large",
            IvaldiError::Io(_) => "io_error",
            IvaldiError::Serialization(_) => "serialization_error",
            IvaldiError::Git(_) => "git_error",
            #[cfg(target_os = "linux")]
            IvaldiError::Systemd(_) => "syslog_error",
            IvaldiError::InvalidArgument(_) => "invalid_arg",
            IvaldiError::Session(_) => "session_error",
            IvaldiError::Journal(_) => "journal_error",
            IvaldiError::Undo(_) => "undo_error",
            IvaldiError::Query(_) => "query_error",
            IvaldiError::Regex(_) => "regex_error",
            IvaldiError::Refactoring(_) => "refactoring_error",
            IvaldiError::WriteCollision(_) => "collision_error",
            IvaldiError::OutsideRoot(_) => "outside_root",
            IvaldiError::PolicyDenied(_) => "policy_deny",
            IvaldiError::Internal(_) => "internal_error",
        }
    }
}
