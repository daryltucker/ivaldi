use crate::undo::state_dir;
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

/// Copy `path` into `<root>/.ivaldi/backups/<sha256>_<name>` (content-
/// addressed, so an identical original is stored once) and return the
/// copy's path with the hash. The state directory is made private and
/// self-ignoring first, and the copy is forced to 0600: `fs::copy` keeps
/// the source mode, so a 0644 source used to leave a 0644 backup.
/// Callers decide WHETHER to copy (the snapshot gate in `write.rs`).
pub fn create_backup(root: &Path, path: &Path) -> Result<(PathBuf, String)> {
    // 1. Calculate Hash
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    let hash = format!("{:x}", hasher.finalize());

    // 2. Determine Backup Path
    let ivaldi_dir = root.join(".ivaldi");
    state_dir::ensure(&ivaldi_dir)?;
    let backup_dir = ivaldi_dir.join("backups");

    let filename = path.file_name().unwrap_or_default().to_string_lossy();
    let backup_path = backup_dir.join(format!("{}_{}", hash, filename));

    // 3. Copy (CAS: an existing copy is the same bytes)
    if !backup_path.exists() {
        fs::copy(path, &backup_path)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&backup_path, fs::Permissions::from_mode(0o600))?;
    }

    Ok((backup_path, hash))
}

pub fn sha256_digest(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}
