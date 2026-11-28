/// Stdin/stdout failure handling: IO errors on stdin must surface as JSON
/// errors (never silently become empty input), and a closed stdout pipe must
/// not panic the process.
use std::io::Write;
use std::process::{Command, Stdio};

fn gazetteer_bin() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_gazetteer"))
}

/// A stdin read failure (EISDIR: stdin is a directory handle) must emit an
/// `IO_ERROR` JSON error on stdout and exit 1 — not be treated as empty input.
#[cfg(unix)]
#[test]
fn test_stdin_read_failure_emits_io_error_json() {
    let dir = tempfile::TempDir::new().unwrap();
    // Opening a directory read-only succeeds on Linux; reading it fails with EISDIR.
    let dir_handle = std::fs::File::open(dir.path()).unwrap();

    let output = Command::new(gazetteer_bin())
        .arg("index")
        .stdin(Stdio::from(dir_handle))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("failed to run gazetteer");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code().unwrap_or(-1),
        1,
        "stdin read failure must exit 1, stderr: {stderr}"
    );
    assert!(!stderr.contains("panicked"), "must not panic: {stderr}");
    let v: serde_json::Value =
        serde_json::from_str(&stdout).expect("stdout must be a JSON error object");
    assert_eq!(
        v["error"]["code"].as_str().unwrap_or(""),
        "IO_ERROR",
        "stdin read failure must map to IO_ERROR, got: {stdout}"
    );
    assert!(
        !v["error"]["message"].as_str().unwrap_or("").is_empty(),
        "error message must describe the failure, got: {stdout}"
    );
}

/// Non-UTF-8 stdin is a malformed request, not an IO failure: it must be
/// reported as INVALID_REQUEST with a message that names the real cause
/// (not the misleading "EOF while parsing" produced by swallowing the error).
#[test]
fn test_invalid_utf8_stdin_reports_clear_invalid_request() {
    let mut child = Command::new(gazetteer_bin())
        .arg("index")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn gazetteer");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(&[0xff, 0xfe, b'{', b'}'])
        .unwrap();
    let output = child.wait_with_output().expect("failed to wait");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code().unwrap_or(-1), 1);
    let v: serde_json::Value =
        serde_json::from_str(&stdout).expect("stdout must be a JSON error object");
    assert_eq!(v["error"]["code"].as_str().unwrap_or(""), "INVALID_REQUEST");
    let message = v["error"]["message"].as_str().unwrap_or("");
    assert!(
        message.contains("UTF-8"),
        "message must name the UTF-8 problem, got: {message}"
    );
    assert!(
        !message.contains("EOF"),
        "message must not be the misleading EOF error, got: {message}"
    );
}

/// If the reader closes stdout before the CLI writes its response (e.g.
/// `gazetteer schema | head -c 0`), the process must exit cleanly instead of
/// panicking on the broken pipe.
///
/// Timing: the child's response is ~20KB, so the first write after the parent
/// drops its read end hits EPIPE. The parent drops the read end immediately
/// after spawn, well before the child reaches its first write.
#[test]
fn test_closed_stdout_pipe_does_not_panic() {
    let mut child = Command::new(gazetteer_bin())
        .arg("schema")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn gazetteer");
    // Close the read end of the child's stdout without reading anything.
    drop(child.stdout.take());

    let output = child.wait_with_output().expect("failed to wait");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("panicked") && !stderr.contains("Broken pipe"),
        "closed stdout must not panic, stderr: {stderr}"
    );
    assert_ne!(
        output.status.code(),
        Some(101),
        "101 is the panic exit code; stderr: {stderr}"
    );
    assert_eq!(
        output.status.code().unwrap_or(-1),
        0,
        "closed stdout on a successful command must exit 0, stderr: {stderr}"
    );
}
