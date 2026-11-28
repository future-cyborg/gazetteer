//! Shared helpers for service operations: timestamp formatting and glob matching.
//!
/// Format a Unix timestamp (seconds since epoch) as ISO 8601 UTC string.
pub fn ts_to_str(ts: Option<i64>) -> Option<String> {
    ts.map(|t| {
        let secs = t.max(0) as u64;
        let s = secs % 60;
        let m = (secs / 60) % 60;
        let h = (secs / 3600) % 24;
        let days = secs / 86400;
        let (year, month, day) = days_to_ymd(days);
        format!("{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}Z")
    })
}

/// Gregorian calendar calculation from days since 1970-01-01.
fn days_to_ymd(days: u64) -> (u64, u64, u64) {
    let z = days + 719468;
    let era = z / 146097;
    let doe = z % 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

/// Glob matching using the `ignore` crate's glob implementation.
pub(crate) fn glob_match(pattern: &str, path: &str) -> bool {
    use ignore::overrides::OverrideBuilder;
    // Build a temporary override with the pattern as an include rule
    // We use a dummy root; the pattern is matched against the path suffix
    let mut builder = OverrideBuilder::new("/");
    // Add as a positive pattern (no leading !)
    if builder.add(pattern).is_err() {
        // Fallback: simple substring check
        return path.contains(pattern.trim_matches('*').trim_matches('/'));
    }
    match builder.build() {
        Ok(overrides) => {
            // The override matches against paths relative to the root
            // Strip leading / from path for matching
            let rel = path.trim_start_matches('/');
            overrides.matched(rel, false).is_whitelist()
        }
        Err(_) => path.contains(pattern.trim_matches('*').trim_matches('/')),
    }
}
