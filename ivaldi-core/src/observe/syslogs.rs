#![allow(clippy::collapsible_if)]

use crate::{AdvisoryMessage, IvaldiResponse};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Log levels for filtering
#[derive(Debug, Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Debug,
    Info,
    Notice,
    Warning,
    Error,
    Critical,
    Alert,
    Emergency,
}

impl LogLevel {
    #[cfg(target_os = "linux")]
    fn to_priority(self) -> i32 {
        match self {
            LogLevel::Emergency => 0,
            LogLevel::Alert => 1,
            LogLevel::Critical => 2,
            LogLevel::Error => 3,
            LogLevel::Warning => 4,
            LogLevel::Notice => 5,
            LogLevel::Info => 6,
            LogLevel::Debug => 7,
        }
    }

    #[cfg(target_os = "linux")]
    fn from_priority(p: i32) -> Self {
        match p {
            0 => LogLevel::Emergency,
            1 => LogLevel::Alert,
            2 => LogLevel::Critical,
            3 => LogLevel::Error,
            4 => LogLevel::Warning,
            5 => LogLevel::Notice,
            6 => LogLevel::Info,
            _ => LogLevel::Debug,
        }
    }
}

/// Arguments for the read_syslogs tool
#[derive(Debug, Serialize, Deserialize, JsonSchema, Clone)]
#[serde(deny_unknown_fields)]
pub struct ReadSyslogsArgs {
    /// systemd unit name (e.g. "ivaldi-server")
    pub service: Option<String>,

    /// Minimum log level to include
    pub level: Option<LogLevel>,

    /// Only entries at or after this point: a duration back from now (`90s`, `10m`, `2h`, `3d`) or an RFC 3339 timestamp. Anything else is refused.
    pub since: Option<String>,

    /// Regex pattern to search for in log messages
    pub pattern: Option<String>,

    /// Maximum number of entries to return (default: 100)
    #[serde(default = "default_limit")]
    pub limit: usize,

    /// Only entries from one boot: "current", "previous", or a 32-hex-digit boot ID (`journalctl --list-boots`). Anything else is refused.
    pub boot: Option<String>,
}

fn default_limit() -> usize {
    100
}

#[cfg(target_os = "linux")]
mod filters;
#[cfg(target_os = "linux")]
use filters::{boot_id, parse_boot, since_cutoff_usec};

/// Structured log entry
#[derive(Debug, Serialize, Deserialize)]
pub struct LogEntry {
    pub timestamp: String,
    pub level: LogLevel,
    pub message: String,
    pub service: Option<String>,
    pub pid: Option<u32>,
    pub fields: HashMap<String, String>,
}

/// Perform syslog read operation (Journald)
pub async fn read_syslogs(args: ReadSyslogsArgs) -> IvaldiResponse<serde_json::Value> {
    #[cfg(target_os = "linux")]
    {
        // Offload to blocking thread
        let res = tokio::task::spawn_blocking(move || read_syslogs_sync(args)).await;

        match res {
            Ok(response) => response,
            Err(e) => IvaldiResponse::from_error(crate::error::IvaldiError::Internal(format!(
                "Blocking task failed: {}",
                e
            ))),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = args;
        IvaldiResponse::from_error(crate::error::IvaldiError::Internal(
            "Systemd logs are only available on Linux".to_string(),
        ))
    }
}

#[cfg(target_os = "linux")]
fn read_syslogs_sync(args: ReadSyslogsArgs) -> IvaldiResponse<serde_json::Value> {
    use crate::error::IvaldiError;
    use systemd::journal;

    let mut journal: journal::Journal = match journal::OpenOptions::default().system(true).open() {
        Ok(j) => j,
        Err(e) => return IvaldiResponse::from_error(IvaldiError::Systemd(e.to_string())),
    };

    // Arguments are checked before the journal is read: a window or boot that
    // does not parse is refused, never widened to the whole journal.
    let cutoff_usec = match args
        .since
        .as_deref()
        .map(|s| since_cutoff_usec(s, chrono::Utc::now().timestamp_micros()))
        .transpose()
    {
        Ok(c) => c,
        Err(msg) => return IvaldiResponse::from_error(IvaldiError::InvalidArgument(msg)),
    };
    let boot = match args.boot.as_deref().map(parse_boot).transpose() {
        Ok(b) => b,
        Err(msg) => return IvaldiResponse::from_error(IvaldiError::InvalidArgument(msg)),
    };

    if let Some(selector) = boot {
        match boot_id(&mut journal, &selector) {
            Ok(Some(id)) => {
                if let Err(e) = journal.match_add("_BOOT_ID", id) {
                    return IvaldiResponse::from_error(IvaldiError::Systemd(e.to_string()));
                }
            }
            // The journal holds no such boot: an honest empty result (the
            // empty-filter advisory below names `boot`).
            Ok(None) => return finish(Vec::new(), &args),
            Err(e) => return IvaldiResponse::from_error(IvaldiError::Systemd(e)),
        }
    }

    // Newest first: read backwards from the tail, and stop at the first entry
    // older than the `since` cutoff.
    if let Err(e) = journal.seek_tail() {
        return IvaldiResponse::from_error(IvaldiError::Systemd(e.to_string()));
    }

    let mut logs = Vec::new();
    let mut count = 0;

    let regex = if let Some(p) = &args.pattern {
        match regex::Regex::new(p) {
            Ok(r) => Some(r),
            Err(e) => {
                return IvaldiResponse::from_error(IvaldiError::InvalidArgument(format!(
                    "Invalid regex: {}",
                    e
                )));
            }
        }
    } else {
        None
    };

    while count < args.limit {
        match journal.previous() {
            Ok(0) => break, // EOF
            Ok(_) => {
                if let Some(cutoff) = cutoff_usec {
                    match journal.timestamp_usec() {
                        Ok(usec) if (usec as i64) < cutoff => break,
                        Ok(_) => {}
                        Err(e) => {
                            return IvaldiResponse::from_error(IvaldiError::Systemd(format!(
                                "failed to read journal entry timestamp: {}",
                                e
                            )));
                        }
                    }
                }

                let service_val = if let Ok(Some(data)) = journal.get_data("_SYSTEMD_UNIT") {
                    data.value()
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                } else {
                    None
                };

                if let Some(s) = &args.service {
                    if service_val.as_ref() != Some(s) {
                        continue;
                    }
                }

                let priority_val = if let Ok(Some(data)) = journal.get_data("PRIORITY") {
                    data.value()
                        .and_then(|b| String::from_utf8_lossy(b).parse::<i32>().ok())
                } else {
                    None
                }
                .unwrap_or(6); // Info default

                if let Some(l) = args.level {
                    if priority_val > l.to_priority() {
                        continue;
                    }
                }

                let message = if let Ok(Some(data)) = journal.get_data("MESSAGE") {
                    data.value()
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                } else {
                    None
                }
                .unwrap_or_default();

                if let Some(re) = &regex {
                    if !re.is_match(&message) {
                        continue;
                    }
                }

                // The entry timestamp comes from the typed accessor
                // (`sd_journal_get_realtime_usec`), not from
                // `get_data("__REALTIME_TIMESTAMP")`: `sd_journal_get_data`
                // returns -EINVAL for the `__`-prefixed native fields.
                //
                // Contract: an Err is a loud, structured failure — never a
                // silent "unknown" over a readable journal; 0 means the journal
                // reports no realtime timestamp for this entry; any other
                // value becomes a real RFC 3339 string.
                let timestamp = match journal.timestamp_usec() {
                    Ok(0) => "unknown".to_string(),
                    Ok(usec) => rfc3339_from_realtime_usec(usec),
                    Err(e) => {
                        return IvaldiResponse::from_error(IvaldiError::Systemd(format!(
                            "failed to read journal entry timestamp: {}",
                            e
                        )));
                    }
                };

                let pid = if let Ok(Some(data)) = journal.get_data("_PID") {
                    data.value()
                        .and_then(|b| String::from_utf8_lossy(b).parse::<u32>().ok())
                } else {
                    None
                };

                logs.push(LogEntry {
                    timestamp,
                    level: LogLevel::from_priority(priority_val),
                    message,
                    service: service_val,
                    pid,
                    fields: HashMap::new(),
                });
                count += 1;
            }
            Err(_) => break,
        }
    }

    finish(logs, &args)
}

/// The success response. An empty result WITH narrowing filters is a
/// distinct fact from an empty journal: the advisory names the filters that
/// matched nothing, so a typo'd service or a too-narrow window is
/// distinguishable from "nothing exists".
#[cfg(target_os = "linux")]
fn finish(logs: Vec<LogEntry>, args: &ReadSyslogsArgs) -> IvaldiResponse<serde_json::Value> {
    let empty = logs.is_empty();
    let mut response = IvaldiResponse::success(serde_json::json!({
        "logs": logs
    }));
    if empty && let Some(advisory) = empty_filter_advisory(args) {
        response = response.with_advisory(advisory);
    }
    response
}

/// The narrowing filters of a `read_syslogs` query, as (filter, hint)
/// pairs — what the query restricted, and the fact an empty result makes
/// each restriction suspect. Shared by the empty-result advisory and its
/// tests.
#[cfg(target_os = "linux")]
fn empty_filters(args: &ReadSyslogsArgs) -> Vec<(String, String)> {
    let mut filters = Vec::new();
    if let Some(s) = &args.service {
        filters.push((
            format!("service '{}'", s),
            "the unit name may not exist on this host — systemctl list-units lists them"
                .to_string(),
        ));
    }
    if args.level.is_some() {
        filters.push((
            "a minimum level".to_string(),
            "no entry in the window reached that level".to_string(),
        ));
    }
    if let Some(p) = &args.pattern {
        filters.push((
            format!("pattern '{}'", p),
            "the pattern may match no message in the window".to_string(),
        ));
    }
    if let Some(s) = &args.since {
        filters.push((
            format!("since '{}'", s),
            "the window may exclude the entries".to_string(),
        ));
    }
    if let Some(b) = &args.boot {
        filters.push((
            format!("boot '{}'", b),
            "the journal may not hold that boot — journalctl --list-boots lists them".to_string(),
        ));
    }
    filters
}

/// The advisory for an empty result while filters were active. None when no
/// filter was supplied — an unfiltered empty journal is the honest "nothing
/// exists" and stays quiet. Separate so it is unit-testable without a live
/// journal.
#[cfg(target_os = "linux")]
fn empty_filter_advisory(args: &ReadSyslogsArgs) -> Option<AdvisoryMessage> {
    let filters = empty_filters(args);
    if filters.is_empty() {
        return None;
    }
    let names: Vec<&str> = filters.iter().map(|(f, _)| f.as_str()).collect();
    let hints: Vec<&str> = filters.iter().map(|(_, h)| h.as_str()).collect();
    Some(AdvisoryMessage::tool_info(format!(
        "no journal entries matched {} — an empty result with filters does not mean the journal is empty ({})",
        names.join(", "),
        hints.join("; ")
    )))
}

/// Convert a journald realtime timestamp — microseconds since the Unix
/// epoch, as returned by `Journal::timestamp_usec()` (CLOCK_REALTIME) —
/// into an RFC 3339 UTC string.
///
/// Separate so it is unit-testable without a live journal. `usec / 1_000_000` is at most u64::MAX / 10^6
/// (~1.8e13), which always fits i64, so the cast cannot wrap; the
/// nanosecond component is below 10^9 and fits u32. chrono's `to_rfc3339`
/// uses `SecondsFormat::AutoSi`: fractional seconds render with the fewest
/// digits that represent them exactly (0, 3, 6, or 9).
#[cfg(target_os = "linux")]
fn rfc3339_from_realtime_usec(usec: u64) -> String {
    let secs = (usec / 1_000_000) as i64;
    let nanos = (usec % 1_000_000) as u32 * 1_000;
    chrono::DateTime::from_timestamp(secs, nanos)
        .map(|dt| dt.to_rfc3339())
        // Outside chrono's representable range — impossible for real journal
        // data; the epoch keeps the field a valid RFC 3339 string.
        .unwrap_or_else(|| "1970-01-01T00:00:00+00:00".to_string())
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
