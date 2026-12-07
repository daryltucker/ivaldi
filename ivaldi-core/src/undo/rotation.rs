//! # Journal rotation and backup pruning
//!
//! ## PURPOSE
//! Keep the journal and `.ivaldi/backups/` bounded: the newest `keep`
//! entries survive, every backup no surviving entry references is deleted.
//! Bounded by count, not age (the operator's rule): deterministic, and it
//! bounds the exposure window of every pre-write copy as well as the disk.
//!
//! ## WHEN
//! After an append, once the file holds more than `keep + slack(keep)` lines, so
//! rotation is amortised rather than on every write. The rewrite happens
//! under the journal's exclusive lock through a temp file persisted over
//! the journal, so a reader never sees a half-written file.

use super::Journal;
use super::types::JournalEntry;
use anyhow::{Context, Result};
use fs2::FileExt;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};

/// Lines past the cap before a rotation runs: half the cap, at most 50.
/// Proportional, so a small cap (tests, a tight `IVALDI_JOURNAL_KEEP`)
/// still rotates; bounded, so a large cap never carries a huge tail.
/// Between rotations the journal holds between `keep` and `keep +
/// slack(keep)` entries.
pub fn slack(keep: usize) -> usize {
    (keep / 2).clamp(1, 50)
}

pub(super) fn rotate_if_needed(journal: &Journal) -> Result<()> {
    let keep = journal.keep();
    let slack = slack(keep);
    let lock = OpenOptions::new()
        .read(true)
        .append(true)
        .open(journal.path())
        .context("Failed to open journal for rotation")?;
    lock.lock_exclusive().context("Failed to lock journal")?;
    let outcome = (|| -> Result<()> {
        let reader = BufReader::new(&lock);
        let lines: Vec<String> = reader
            .lines()
            .collect::<std::io::Result<Vec<_>>>()?
            .into_iter()
            .filter(|l| !l.trim().is_empty())
            .collect();
        if lines.len() <= keep + slack {
            return Ok(());
        }
        let kept: Vec<&String> = lines.iter().skip(lines.len() - keep).collect();
        let dir = journal
            .path()
            .parent()
            .context("journal has no parent directory")?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        for line in &kept {
            writeln!(tmp, "{}", line)?;
        }
        tmp.flush()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o600))?;
        }
        tmp.persist(journal.path())
            .map_err(|e| anyhow::anyhow!("Failed to replace journal: {}", e))?;

        if let Some(backups) = journal.backups_dir() {
            let referenced: HashSet<std::path::PathBuf> = kept
                .iter()
                .filter_map(|l| serde_json::from_str::<JournalEntry>(l).ok())
                .filter_map(|e| e.backup_ref)
                .filter_map(|p| p.file_name().map(std::path::PathBuf::from))
                .collect();
            prune_backups(backups, &referenced)?;
        }
        Ok(())
    })();
    let _ = lock.unlock();
    outcome
}

/// Delete every file in `backups` whose name no surviving entry references.
fn prune_backups(
    backups: &std::path::Path,
    referenced: &HashSet<std::path::PathBuf>,
) -> Result<()> {
    let Ok(entries) = fs::read_dir(backups) else {
        return Ok(());
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let name = std::path::PathBuf::from(entry.file_name());
        if !referenced.contains(&name) && entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}
