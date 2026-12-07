//! # Undo Journal Module
//!
//! ## PURPOSE
//! The project's event log: one line per file write and per command run,
//! with the parameters it was called with; plus the pre-write copies that
//! make a write undoable. Layout: `<project_root>/.ivaldi/journal.jsonl`
//! and `.ivaldi/backups/` (`state_dir`), bounded by `rotation`, read back
//! by `undoer`.
//!
//! ## PHILOSOPHY
//! - **Concurrency Safe**: file locking (`fs2`) for multiple agents/processes.
//! - **Append Only**: history only moves forward; rotation drops the
//!   oldest lines, never rewrites one.
//! - **Events, not copies, for ignored files**: a git-ignored target is
//!   journaled with hashed parameters and no snapshot (`state_dir`).
//! - **JSONL**: simple, corrupt-resistant, streamable.

pub mod rotation;
pub mod state_dir;
pub mod types;
mod undoer;

pub use undoer::{UndoResult, Undoer, restore_original};

use anyhow::{Context, Result};
use fs2::FileExt;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use types::{ActionType, JournalEntry};

/// Arguments for the undo tool
///
/// **Behavior**: Reverts the last file operation recorded in this project's journal (`.ivaldi/journal.jsonl` at the project root) and reports what it did: `restored: true` with the path, or `restored: false` with a `reason` — `not_snapshotted` (the file is git-ignored, so no copy was kept and it is left as it is) or `outside_project`. Either way the entry is consumed, so each call steps back exactly one operation. Commands (`run_command`) are journal events, never undone.
/// **Safety**:
/// - **Checksum Verification**: refuses when the file changed since the operation.
/// - **Journaling**: the undo itself is logged as a new operation.
///   **Usage**: Call immediately if a `write_file` or `edit_file` had unintended consequences. Undo only restores files inside the project.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UndoArgs {
    // No `path`: it only anchored an upward project-root walk, and there is
    // no walk any more — the journal is always the project's.
}

/// The Journal manager.
pub struct Journal {
    path: PathBuf,
    /// `.ivaldi/backups/` when opened for a project; pruned on rotation.
    backups_dir: Option<PathBuf>,
    /// Entries kept after rotation.
    keep: usize,
}

impl Journal {
    /// Operations kept by default (the operator's rule: bound by count, not
    /// age). Override with `IVALDI_JOURNAL_KEEP`.
    pub const DEFAULT_KEEP: usize = 100;

    /// The project's journal at `<root>/.ivaldi/journal.jsonl`, with
    /// backup pruning and the configured cap.
    pub fn for_project(root: &Path) -> Result<Self> {
        let keep = std::env::var("IVALDI_JOURNAL_KEEP")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|k| *k > 0)
            .unwrap_or(Self::DEFAULT_KEEP);
        Self::for_project_with_keep(root, keep)
    }

    /// `for_project` with an explicit cap.
    pub fn for_project_with_keep(root: &Path, keep: usize) -> Result<Self> {
        let ivaldi = root.join(".ivaldi");
        let mut journal = Self::open(ivaldi.join("journal.jsonl"))?;
        journal.backups_dir = Some(ivaldi.join("backups"));
        journal.keep = keep.max(1);
        Ok(journal)
    }

    /// Open a journal at the specified path (tests use a bare file in a
    /// tempdir: no pruning, default cap). Creates the file and parents;
    /// when the parent is a `.ivaldi` directory it is made private and
    /// self-ignoring on every open, so an older build's directory heals.
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            if !path.exists() {
                File::create(&path)?;
            }
            if parent.file_name().is_some_and(|n| n == ".ivaldi") {
                state_dir::ensure(parent).context("Failed to prepare .ivaldi/")?;
            }
        } else if !path.exists() {
            File::create(&path)?;
        }

        Ok(Self {
            path,
            backups_dir: None,
            keep: Self::DEFAULT_KEEP,
        })
    }

    /// The journal file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Append an entry to the journal safely (exclusive lock), then
    /// rotate when the file has grown past the cap plus slack.
    pub fn append(&self, entry: &JournalEntry) -> Result<()> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .context("Failed to open journal for appending")?;

        // Critical Section: Lock
        file.lock_exclusive().context("Failed to lock journal")?;

        let write_result = (|| -> Result<()> {
            let mut writer = std::io::BufWriter::new(&file);
            let json = serde_json::to_string(&entry)?;
            writeln!(writer, "{}", json)?;
            writer.flush()?;
            Ok(())
        })();

        // Unlock regardless of write result
        // Note: File lock is released when file is dropped/closed, but explicit unlock is good hygiene.
        let _ = file.unlock();

        write_result.context("Failed to append entry to journal")?;
        rotation::rotate_if_needed(self)
    }

    pub(crate) fn backups_dir(&self) -> Option<&Path> {
        self.backups_dir.as_deref()
    }

    pub(crate) fn keep(&self) -> usize {
        self.keep
    }

    /// Read all entries from the journal.
    /// Locks the file (shared) for reading.
    pub fn read_all(&self) -> Result<Vec<JournalEntry>> {
        let file = File::open(&self.path).context("Failed to open journal for reading")?;

        // Shared lock allows multiple readers but no writers
        file.lock_shared()
            .context("Failed to acquire shared lock on journal")?;

        let reader = BufReader::new(&file);
        let mut entries = Vec::new();

        for line in reader.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let entry: JournalEntry = serde_json::from_str(&line)
                .with_context(|| format!("Failed to parse journal line: {}", line))?;
            entries.push(entry);
        }

        let _ = file.unlock();
        Ok(entries)
    }

    /// Get the latest entry (tail).
    /// Optimisation: Seek to end and read backwards to avoid O(N) memory risk.
    pub fn head(&self) -> Result<Option<JournalEntry>> {
        let mut file = File::open(&self.path).context("Failed to open journal for reading")?;
        file.lock_shared()
            .context("Failed to acquire shared lock")?;

        let metadata = file.metadata()?;
        let mut file_size = metadata.len();
        if file_size == 0 {
            let _ = file.unlock();
            return Ok(None);
        }

        let mut buffer = [0u8; 1024];
        let mut line_bytes = Vec::new();

        // 1. Check for trailing newline
        file.seek(SeekFrom::End(-1))?;
        let mut last_byte = [0u8; 1];
        file.read_exact(&mut last_byte)?;
        if last_byte[0] == b'\n' {
            file_size -= 1;
        }

        let mut pos = file_size;
        let mut found_line = false;

        while pos > 0 && !found_line {
            let read_size = std::cmp::min(pos, buffer.len() as u64);
            pos -= read_size;
            file.seek(SeekFrom::Start(pos))?;
            file.read_exact(&mut buffer[..read_size as usize])?;

            for i in (0..read_size as usize).rev() {
                if buffer[i] == b'\n' {
                    if !line_bytes.is_empty() {
                        found_line = true;
                        break;
                    }
                } else {
                    line_bytes.push(buffer[i]);
                }
            }
        }

        let result = if !line_bytes.is_empty() {
            line_bytes.reverse();
            let line = String::from_utf8(line_bytes)
                .map_err(|e| anyhow::anyhow!("Invalid UTF-8 in journal: {}", e))?;
            let entry: JournalEntry = serde_json::from_str(&line)
                .with_context(|| format!("Failed to parse journal line: {}", line))?;
            Ok(Some(entry))
        } else {
            Ok(None)
        };

        let _ = file.unlock();
        result
    }

    /// Find the last file operation that hasn't been undone yet, scanning
    /// backwards. Every `Undo` entry cancels the next older file operation;
    /// `Exec` events are not file operations and are stepped over.
    pub fn find_last_undoable(&self) -> Result<Option<JournalEntry>> {
        let mut file = File::open(&self.path).context("Failed to open journal for reading")?;
        file.lock_shared()
            .context("Failed to acquire shared lock")?;

        let metadata = file.metadata()?;
        let mut file_size = metadata.len();
        if file_size == 0 {
            let _ = file.unlock();
            return Ok(None);
        }

        let mut buffer = [0u8; 4096];
        let mut current_line = Vec::new();
        let mut undos_to_skip = 0;

        // Skip potential trailing newline
        file.seek(SeekFrom::End(-1))?;
        let mut b = [0u8; 1];
        file.read_exact(&mut b)?;
        if b[0] == b'\n' {
            file_size -= 1;
        }

        let mut pos = file_size;
        // One line, newest first; `Some(entry)` ends the scan.
        let mut consider = |line: &[u8]| -> Result<Option<JournalEntry>> {
            let line = String::from_utf8(line.to_vec())
                .map_err(|e| anyhow::anyhow!("Invalid UTF-8: {}", e))?;
            let entry: JournalEntry = serde_json::from_str(&line)?;
            match entry.action {
                ActionType::Exec => Ok(None),
                ActionType::Undo => {
                    undos_to_skip += 1;
                    Ok(None)
                }
                _ if undos_to_skip > 0 => {
                    undos_to_skip -= 1;
                    Ok(None)
                }
                _ => Ok(Some(entry)),
            }
        };

        while pos > 0 {
            let chunk_size = std::cmp::min(pos, buffer.len() as u64);
            pos -= chunk_size;
            file.seek(SeekFrom::Start(pos))?;
            file.read_exact(&mut buffer[..chunk_size as usize])?;

            for i in (0..chunk_size as usize).rev() {
                if buffer[i] == b'\n' {
                    if !current_line.is_empty() {
                        current_line.reverse();
                        let found = consider(&current_line)?;
                        current_line.clear();
                        if found.is_some() {
                            let _ = file.unlock();
                            return Ok(found);
                        }
                    }
                } else {
                    current_line.push(buffer[i]);
                }
            }
        }

        // Handle the first line
        let mut found = None;
        if !current_line.is_empty() {
            current_line.reverse();
            found = consider(&current_line)?;
        }

        let _ = file.unlock();
        Ok(found)
    }
}
