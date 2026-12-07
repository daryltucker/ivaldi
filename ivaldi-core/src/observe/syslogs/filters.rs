//! `read_syslogs` argument parsing (`since`, `boot`) and the boot-ID lookup.

/// Parse `since` into a realtime cutoff in microseconds since the Unix
/// epoch: `<N>s|m|h|d` counted back from `now_usec`, or an RFC 3339
/// timestamp. Anything else is an error naming the accepted forms — an
/// unparsed window must never widen silently to the whole journal.
pub(crate) fn since_cutoff_usec(since: &str, now_usec: i64) -> Result<i64, String> {
    let s = since.trim();
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return Ok(dt.timestamp_micros());
    }
    let refused = || {
        format!(
            "since '{}' is not a duration (90s, 10m, 2h, 3d) or an RFC 3339 timestamp",
            since
        )
    };
    let (digits, unit) = s.split_at(s.len().saturating_sub(1));
    let n: i64 = digits
        .parse()
        .ok()
        .filter(|n| *n >= 0)
        .ok_or_else(refused)?;
    let per_unit = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        _ => return Err(refused()),
    };
    n.checked_mul(per_unit * 1_000_000)
        .map(|usec| now_usec - usec)
        .ok_or_else(refused)
}

/// Which boot a `boot` argument names.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum BootSelector {
    Current,
    Previous,
    Id(String),
}

pub(crate) fn parse_boot(boot: &str) -> Result<BootSelector, String> {
    let b = boot.trim();
    match b {
        "current" | "0" => Ok(BootSelector::Current),
        "previous" | "-1" => Ok(BootSelector::Previous),
        _ if b.len() == 32 && b.chars().all(|c| c.is_ascii_hexdigit()) => {
            Ok(BootSelector::Id(b.to_ascii_lowercase()))
        }
        _ => Err(format!(
            "boot '{}' is not \"current\", \"previous\" or a 32-hex-digit boot ID",
            boot
        )),
    }
}

/// The boot ID a selector names, as the journal's `_BOOT_ID` (32 lowercase
/// hex digits). `Ok(None)` = the journal holds no such boot. "previous" is
/// the boot of the newest entry written before the current boot's first one.
#[cfg(target_os = "linux")]
pub(crate) fn boot_id(
    journal: &mut systemd::journal::Journal,
    selector: &BootSelector,
) -> Result<Option<String>, String> {
    let current = || {
        systemd::id128::Id128::from_boot()
            .map(|id| id.to_string())
            .map_err(|e| format!("cannot read the current boot ID: {}", e))
    };
    match selector {
        BootSelector::Id(id) => Ok(Some(id.clone())),
        BootSelector::Current => current().map(Some),
        BootSelector::Previous => {
            let current = current()?;
            let err = |e: std::io::Error| e.to_string();
            journal
                .match_add("_BOOT_ID", current.clone())
                .map_err(err)?;
            journal.seek_head().map_err(err)?;
            let first_of_current = if journal.next().map_err(err)? > 0 {
                Some(journal.timestamp_usec().map_err(err)?)
            } else {
                None
            };
            journal.match_flush().map_err(err)?;
            let Some(t0) = first_of_current else {
                return Ok(None);
            };
            journal.seek_realtime_usec(t0).map_err(err)?;
            while journal.previous().map_err(err)? > 0 {
                let id = journal
                    .get_data("_BOOT_ID")
                    .map_err(err)?
                    .and_then(|d| d.value().map(|b| String::from_utf8_lossy(b).into_owned()));
                if let Some(id) = id
                    && id != current
                {
                    return Ok(Some(id));
                }
            }
            Ok(None)
        }
    }
}
