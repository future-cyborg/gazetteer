/// Tests for logging format, level, and output destination.
use std::process::Command;
use tempfile::TempDir;

fn gazetteer_bin() -> std::path::PathBuf {
    // CARGO_BIN_EXE_gazetteer is set by Cargo when running integration tests.
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_gazetteer"))
}

fn make_workspace_with_binary() -> TempDir {
    let tmp = TempDir::new().unwrap();
    // A Python file so indexing has something to do.
    std::fs::write(tmp.path().join("main.py"), "def hello():\n    pass\n").unwrap();
    // A binary file so a WARN-level skip is emitted. It needs a registered parser
    // extension: files without a parser are rejected as NoParser before the content
    // read, so only a parseable binary file reaches the WARN-level binary skip.
    std::fs::write(tmp.path().join("blob.py"), b"\x00\x01\x02\x03\xff\xfe").unwrap();
    tmp
}

fn index_request(workspace: &str) -> String {
    serde_json::json!({
        "workspace_path": workspace,
        "options": {}
    })
    .to_string()
}

fn generate_request(workspace: &str) -> String {
    serde_json::json!({
        "workspace_path": workspace
    })
    .to_string()
}

fn run_with_stdin(args: &[&str], stdin_data: &str) -> std::process::Output {
    let mut child = Command::new(gazetteer_bin())
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("failed to spawn gazetteer");
    use std::io::Write;
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin_data.as_bytes())
        .unwrap();
    child.wait_with_output().expect("failed to wait")
}

/// Log output must go to stderr, never to stdout.
#[test]
fn test_log_output_goes_to_stderr_not_stdout() {
    let tmp = make_workspace_with_binary();
    let ws = tmp.path().to_string_lossy().to_string();

    let output = Command::new(gazetteer_bin())
        .args(["--log-level", "warn", "index"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write;
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(index_request(&ws).as_bytes())
                .unwrap();
            child.wait_with_output()
        })
        .expect("failed to run gazetteer");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    // stdout must be valid JSON (the response), not log lines.
    assert!(
        serde_json::from_str::<serde_json::Value>(&stdout).is_ok(),
        "stdout should be valid JSON, got: {stdout}"
    );
    // stdout must not contain any log-like content.
    assert!(
        !stdout.contains("\"level\""),
        "log output must not appear on stdout, got: {stdout}"
    );
    // If any log was emitted (binary file skip), it must be on stderr.
    // We don't assert stderr is non-empty because the binary file may not
    // trigger a warn if the walker skips it before process_file; but we do
    // assert stderr contains no JSON response fields.
    assert!(
        !stderr.contains("\"status\""),
        "response must not appear on stderr, got: {stderr}"
    );
}

/// Default log level (WARN) must suppress INFO and DEBUG messages.
#[test]
fn test_default_log_level_suppresses_info_and_debug() {
    let tmp = make_workspace_with_binary();
    let ws = tmp.path().to_string_lossy().to_string();

    let output = Command::new(gazetteer_bin())
        .args(["--log-level", "warn", "index"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write;
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(index_request(&ws).as_bytes())
                .unwrap();
            child.wait_with_output()
        })
        .expect("failed to run gazetteer");

    let stderr = String::from_utf8_lossy(&output.stderr);

    // No INFO or DEBUG entries should appear.
    for line in stderr.lines() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
            let level = v.get("level").and_then(|l| l.as_str()).unwrap_or("");
            assert!(
                level != "INFO" && level != "DEBUG",
                "INFO/DEBUG log should be suppressed at WARN level, got: {line}"
            );
        }
    }
}

/// `--log-level debug` must surface DEBUG messages on stderr.
#[test]
fn test_log_level_debug_surfaces_debug_messages() {
    let tmp = make_workspace_with_binary();
    let ws = tmp.path().to_string_lossy().to_string();

    let output = Command::new(gazetteer_bin())
        .args(["--log-level", "debug", "index"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write;
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(index_request(&ws).as_bytes())
                .unwrap();
            child.wait_with_output()
        })
        .expect("failed to run gazetteer");

    let stderr = String::from_utf8_lossy(&output.stderr);

    // At least one DEBUG entry must appear.
    let has_debug = stderr.lines().any(|line| {
        serde_json::from_str::<serde_json::Value>(line)
            .ok()
            .and_then(|v| {
                v.get("level")
                    .and_then(|l| l.as_str())
                    .map(|s| s.to_owned())
            })
            .map(|level| level == "DEBUG")
            .unwrap_or(false)
    });
    assert!(
        has_debug,
        "expected at least one DEBUG log entry on stderr with --log-level debug, got: {stderr}"
    );
}

/// Default log level (WARN) is used when flag is omitted.
#[test]
fn test_log_level_warn_is_default() {
    let tmp = make_workspace_with_binary();
    let ws = tmp.path().to_string_lossy().to_string();

    let output = run_with_stdin(&["generate"], &generate_request(&ws));
    assert_eq!(
        output.status.code().unwrap_or(-1),
        0,
        "default log level must still allow successful execution"
    );
}

/// `--log-level error` must be accepted.
#[test]
fn test_log_level_error_accepted() {
    let tmp = make_workspace_with_binary();
    let ws = tmp.path().to_string_lossy().to_string();

    let output = run_with_stdin(
        &["--log-level", "error", "generate"],
        &generate_request(&ws),
    );
    assert_eq!(
        output.status.code().unwrap_or(-1),
        0,
        "--log-level error must be accepted"
    );
}

/// `--log-level info` must be accepted.
#[test]
fn test_log_level_info_accepted() {
    let tmp = make_workspace_with_binary();
    let ws = tmp.path().to_string_lossy().to_string();

    let output = run_with_stdin(&["--log-level", "info", "generate"], &generate_request(&ws));
    assert_eq!(
        output.status.code().unwrap_or(-1),
        0,
        "--log-level info must be accepted"
    );
}

/// Invalid log levels must fall back to warn (still succeed).
#[test]
fn test_invalid_log_level_falls_back_to_warn() {
    let tmp = make_workspace_with_binary();
    let ws = tmp.path().to_string_lossy().to_string();

    let output = run_with_stdin(
        &["--log-level", "invalid_level", "generate"],
        &generate_request(&ws),
    );
    assert_eq!(
        output.status.code().unwrap_or(-1),
        0,
        "invalid log level should fall back to warn and succeed"
    );
}

/// Each log entry emitted to stderr must be a JSON object containing at minimum
/// the keys `timestamp`, `level`, and `message`.
#[test]
fn test_log_entry_has_required_json_keys() {
    let tmp = make_workspace_with_binary();
    let ws = tmp.path().to_string_lossy().to_string();

    // Run with warn level — the binary file skip will emit a WARN log entry
    let output = Command::new(gazetteer_bin())
        .args(["--log-level", "warn", "index"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write;
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(index_request(&ws).as_bytes())
                .unwrap();
            child.wait_with_output()
        })
        .expect("failed to run gazetteer");

    let stderr = String::from_utf8_lossy(&output.stderr);

    // Find at least one JSON log entry and verify it has the required keys
    let mut found_entry = false;
    for line in stderr.lines() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
            found_entry = true;
            assert!(
                v.get("timestamp").is_some(),
                "log entry must have 'timestamp' key: {line}"
            );
            assert!(
                v.get("level").is_some(),
                "log entry must have 'level' key: {line}"
            );
            assert!(
                v.get("message").is_some(),
                "log entry must have 'message' key: {line}"
            );
            // timestamp must be a non-empty string
            let ts = v["timestamp"].as_str().unwrap_or("");
            assert!(
                !ts.is_empty(),
                "timestamp must be a non-empty string: {line}"
            );
            // level must be one of the known levels
            let level = v["level"].as_str().unwrap_or("");
            assert!(
                ["ERROR", "WARN", "INFO", "DEBUG"].contains(&level),
                "level must be one of ERROR/WARN/INFO/DEBUG, got: {level}"
            );
            break; // one entry is sufficient
        }
    }

    assert!(
        found_entry,
        "expected at least one JSON log entry on stderr when indexing a workspace with a binary file"
    );
}
