//! The atomic write: temp file beside the real file, then rename over it —
//! without the two things a bare rename loses: the file's mode, and the
//! symlink chain.
//!
//! - **The file's mode.** `NamedTempFile` is created 0600; persisted as-is it
//!   made every edited file owner-only and stripped `+x` from scripts. An
//!   existing file keeps its permissions; a new file gets `0666` minus the
//!   umask, exactly what `cat >` would have produced.
//! - **The symlink.** Renaming onto a link replaces the link and leaves the file
//!   it pointed at untouched. The chain is followed first, so the write lands on
//!   the real file and the link survives.
//!
//! Ownership is kept where the OS allows it; when it cannot be (another user's
//! file) or the file has other hard links (a rename detaches this name), the
//! write still happens and a Warning says what changed.

use crate::AdvisoryMessage;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// How many links to follow before calling it a loop (Linux's own limit).
const MAX_LINK_HOPS: usize = 40;

/// The path a write must replace: `path` itself, or the end of its symlink
/// chain (relative link targets resolve against the link's directory). A
/// dangling link resolves to the missing file, which the write then creates.
pub fn resolve_write_target(path: &Path) -> io::Result<PathBuf> {
    let mut current = path.to_path_buf();
    for _ in 0..MAX_LINK_HOPS {
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let target = fs::read_link(&current)?;
                current = if target.is_absolute() {
                    target
                } else {
                    current.parent().unwrap_or(Path::new(".")).join(target)
                };
            }
            _ => return Ok(current),
        }
    }
    Err(io::Error::other(format!(
        "{}: more than {} levels of symbolic links",
        path.display(),
        MAX_LINK_HOPS
    )))
}

/// Write `content` to `target` (already resolved by `resolve_write_target`)
/// atomically, preserving mode (and ownership where permitted). Returns the
/// advisories for anything that could not be preserved.
pub fn persist(target: &Path, content: &[u8]) -> io::Result<Vec<AdvisoryMessage>> {
    let parent = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    fs::create_dir_all(parent)?;
    let existing = fs::metadata(target).ok();

    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        // Mode passed to open(2): umask applies, as for any newly created file.
        // An existing file's mode is set explicitly below (no umask).
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o666));
    }
    let mut temp = builder.tempfile_in(parent)?;
    temp.write_all(content)?;

    let mut advisories = Vec::new();
    if let Some(meta) = &existing {
        fs::set_permissions(temp.path(), meta.permissions())?;
        #[cfg(unix)]
        advisories.extend(keep_ownership(temp.as_file(), target, meta));
    }
    temp.persist(target).map_err(|e| e.error)?;
    Ok(advisories)
}

#[cfg(unix)]
fn keep_ownership(file: &fs::File, target: &Path, meta: &fs::Metadata) -> Vec<AdvisoryMessage> {
    use std::os::unix::fs::MetadataExt;
    let mut out = Vec::new();
    let (uid, gid) = (meta.uid(), meta.gid());
    let changed = match file.metadata() {
        Ok(new) => new.uid() != uid || new.gid() != gid,
        Err(_) => false,
    };
    if changed && std::os::unix::fs::fchown(file, Some(uid), Some(gid)).is_err() {
        out.push(AdvisoryMessage::tool_warn(serde_json::json!({
            "ownership_changed": target.display().to_string(),
            "was": format!("{uid}:{gid}"),
            "note": "The file belonged to another user/group and could not be handed back after the atomic write; it is now owned by the server's user. Permissions were kept."
        })));
    }
    if meta.nlink() > 1 {
        out.push(AdvisoryMessage::tool_warn(serde_json::json!({
            "hard_links_detached": target.display().to_string(),
            "links": meta.nlink(),
            "note": "The file had other hard links. The atomic write replaced this name only; the other names still hold the previous content."
        })));
    }
    out
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn mode(p: &Path) -> u32 {
        fs::metadata(p).unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn an_existing_file_keeps_its_mode() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("run.sh");
        fs::write(&f, "echo hi\n").unwrap();
        fs::set_permissions(&f, fs::Permissions::from_mode(0o755)).unwrap();
        persist(&f, b"echo hello\n").unwrap();
        assert_eq!(mode(&f), 0o755);
        assert_eq!(fs::read_to_string(&f).unwrap(), "echo hello\n");
    }

    #[test]
    fn a_new_file_gets_the_umask_default_not_0600() {
        let dir = tempfile::tempdir().unwrap();
        let probe = dir.path().join("probe");
        fs::File::create(&probe).unwrap(); // what the umask makes of 0666
        let f = dir.path().join("new.txt");
        persist(&f, b"x").unwrap();
        assert_eq!(mode(&f), mode(&probe));
    }

    #[test]
    fn a_symlink_is_written_through_and_survives() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.json");
        let link = dir.path().join("link.json");
        fs::write(&real, "{}\n").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o644)).unwrap();
        symlink("real.json", &link).unwrap();

        let target = resolve_write_target(&link).unwrap();
        assert_eq!(target, dir.path().join("real.json"));
        persist(&target, b"{\"a\": 1}\n").unwrap();

        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&real).unwrap(), "{\"a\": 1}\n");
        assert_eq!(mode(&real), 0o644);
    }

    #[test]
    fn a_chain_and_a_dangling_link_resolve_to_the_end() {
        let dir = tempfile::tempdir().unwrap();
        symlink("b", dir.path().join("a")).unwrap();
        symlink("c", dir.path().join("b")).unwrap();
        assert_eq!(
            resolve_write_target(&dir.path().join("a")).unwrap(),
            dir.path().join("c")
        );
    }

    #[test]
    fn a_link_loop_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        symlink("y", dir.path().join("x")).unwrap();
        symlink("x", dir.path().join("y")).unwrap();
        assert!(resolve_write_target(&dir.path().join("x")).is_err());
    }

    #[test]
    fn a_second_hard_link_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("f");
        fs::write(&f, "a").unwrap();
        fs::hard_link(&f, dir.path().join("g")).unwrap();
        let advs = persist(&f, b"b").unwrap();
        assert!(
            advs.iter()
                .any(|a| a.content.to_string().contains("hard_links_detached")),
            "{advs:?}"
        );
    }
}
