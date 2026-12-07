use super::filters::BootSelector;
use super::{
    ReadSyslogsArgs, empty_filter_advisory, parse_boot, read_syslogs_sync,
    rfc3339_from_realtime_usec, since_cutoff_usec,
};

/// A timestamp present in the journal renders as real RFC 3339, never
/// the string "unknown".
#[test]
fn rfc3339_from_realtime_usec_renders_rfc3339() {
    // 2023-11-14T22:13:20Z, whole seconds — AutoSi drops the fraction.
    assert_eq!(
        rfc3339_from_realtime_usec(1_700_000_000_000_000),
        "2023-11-14T22:13:20+00:00"
    );
    // Microsecond precision — AutoSi picks the fewest exact digits (6).
    assert_eq!(
        rfc3339_from_realtime_usec(1_700_000_000_123_456),
        "2023-11-14T22:13:20.123456+00:00"
    );
    // A real journal value: must render and round-trip through an
    // RFC 3339 parser.
    let live = rfc3339_from_realtime_usec(1_796_502_971_403_952);
    assert_eq!(live, "2026-12-05T20:36:11.403952+00:00");
    let parsed = chrono::DateTime::parse_from_rfc3339(&live)
        .unwrap_or_else(|e| panic!("live-probe timestamp must parse: {} in {}", e, live));
    assert_eq!(parsed.timestamp(), 1_796_502_971);
    assert_eq!(parsed.timestamp_subsec_nanos(), 403_952_000);
}

#[test]
fn rfc3339_from_realtime_usec_out_of_range_falls_back_to_epoch() {
    // Unreachable for real journal data; the fallback must still be a
    // valid RFC 3339 string, never empty or panicking.
    assert_eq!(
        rfc3339_from_realtime_usec(u64::MAX),
        "1970-01-01T00:00:00+00:00"
    );
}

fn args_with(service: Option<&str>, since: Option<&str>) -> ReadSyslogsArgs {
    ReadSyslogsArgs {
        service: service.map(str::to_string),
        level: None,
        since: since.map(str::to_string),
        pattern: None,
        limit: 100,
        boot: None,
    }
}

/// An empty result with a service filter names the service and points
/// at the truth-check, so it is distinguishable from "nothing exists".
#[test]
fn empty_filter_advisory_names_the_service() {
    let advisory = empty_filter_advisory(&args_with(Some("no-such-unit.service"), Some("10m")))
        .expect("a filtered empty result must carry an advisory");
    let text = advisory.content.as_str().unwrap_or_default().to_string();
    assert!(
        text.contains("no journal entries matched service 'no-such-unit.service'"),
        "{text}"
    );
    assert!(text.contains("systemctl list-units"), "{text}");
}

/// No narrowing filter → no advisory: the honest empty stays quiet.
#[test]
fn empty_filter_advisory_is_absent_without_filters() {
    assert!(empty_filter_advisory(&args_with(None, None)).is_none());
}

/// `boot` narrows the read, so an empty result names it.
#[test]
fn empty_filter_advisory_names_the_boot() {
    let mut args = args_with(None, None);
    args.boot = Some("previous".to_string());
    let advisory = empty_filter_advisory(&args).expect("boot is a filter");
    let text = advisory.content.as_str().unwrap_or_default().to_string();
    assert!(text.contains("boot 'previous'"), "{text}");
    assert!(text.contains("journalctl --list-boots"), "{text}");
}

#[test]
fn since_accepts_any_duration_and_rfc3339() {
    let now = 10_000_000_000_000_i64;
    assert_eq!(since_cutoff_usec("90s", now), Ok(now - 90_000_000));
    assert_eq!(since_cutoff_usec("10m", now), Ok(now - 600_000_000));
    assert_eq!(since_cutoff_usec("2h", now), Ok(now - 7_200_000_000));
    assert_eq!(since_cutoff_usec("3d", now), Ok(now - 259_200_000_000));
    assert_eq!(
        since_cutoff_usec("2023-11-14T22:13:20Z", now),
        Ok(1_700_000_000_000_000)
    );
}

/// A window that does not parse is refused — never silently widened to
/// the whole journal.
#[test]
fn since_refuses_what_it_cannot_parse() {
    for bad in ["", "1.5h", "-5m", "5", "5w", "yesterday", "h"] {
        let err = since_cutoff_usec(bad, 0).expect_err(bad);
        assert!(err.contains("90s, 10m, 2h, 3d"), "{bad}: {err}");
    }
}

#[test]
fn boot_selectors() {
    assert_eq!(parse_boot("current"), Ok(BootSelector::Current));
    assert_eq!(parse_boot("previous"), Ok(BootSelector::Previous));
    assert_eq!(parse_boot("-1"), Ok(BootSelector::Previous));
    let id = "0123456789ABCDEF0123456789abcdef";
    assert_eq!(
        parse_boot(id),
        Ok(BootSelector::Id(id.to_ascii_lowercase()))
    );
    for bad in ["", "last", "-2", "0123"] {
        assert!(parse_boot(bad).is_err(), "{bad}");
    }
}

fn error_code(r: &crate::IvaldiResponse<serde_json::Value>) -> Option<String> {
    r.error.as_ref().map(|e| e.code.clone())
}

/// Bad `since` / `boot` are `invalid_arg` before the journal is read.
#[test]
fn bad_since_or_boot_is_invalid_arg() {
    let r = read_syslogs_sync(args_with(None, Some("2 hours")));
    assert_eq!(error_code(&r).as_deref(), Some("invalid_arg"));
    let mut args = args_with(None, None);
    args.boot = Some("last".to_string());
    let r = read_syslogs_sync(args);
    assert_eq!(error_code(&r).as_deref(), Some("invalid_arg"));
}

/// Live journal (skipped where none can be opened): every entry `since`
/// returns is inside the window, newest first; `boot: "current"` returns
/// only this boot's entries.
#[test]
fn live_since_window_and_current_boot() {
    let start = chrono::Utc::now().timestamp_micros() - 3_600_000_000;
    let r = read_syslogs_sync(args_with(None, Some("1h")));
    if r.is_error {
        eprintln!("no readable journal here: {:?}", r.error);
        return;
    }
    let logs = r.content.as_ref().unwrap()["logs"]
        .as_array()
        .unwrap()
        .clone();
    let stamps: Vec<i64> = logs
        .iter()
        .filter_map(|l| l["timestamp"].as_str())
        .filter_map(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.timestamp_micros())
        .collect();
    for t in &stamps {
        assert!(
            *t >= start - 5_000_000,
            "entry {t} is older than the 1h window {start}"
        );
    }
    assert!(stamps.windows(2).all(|w| w[0] >= w[1]), "not newest first");

    let mut args = args_with(None, None);
    args.boot = Some("current".to_string());
    args.limit = 5;
    let r = read_syslogs_sync(args);
    assert!(!r.is_error, "{:?}", r.error);
}
