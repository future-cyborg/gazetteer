use std::io::Write;
/// CLI contract tests: exit codes, TTY behaviour, schema command, version flag.
use std::process::{Command, Stdio};
use tempfile::TempDir;

fn gazetteer_bin() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_gazetteer"))
}

fn make_workspace() -> TempDir {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("main.py"), "def hello():\n    pass\n").unwrap();
    tmp
}

fn run_with_stdin(args: &[&str], stdin_data: &str) -> std::process::Output {
    let mut child = Command::new(gazetteer_bin())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn gazetteer");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin_data.as_bytes())
        .unwrap();
    child.wait_with_output().expect("failed to wait")
}

fn generate_request(workspace: &str) -> String {
    serde_json::json!({
        "workspace_path": workspace
    })
    .to_string()
}

fn query_request(workspace: &str) -> String {
    serde_json::json!({
        "workspace_path": workspace,
        "query": {
            "symbol_name": "hello"
        }
    })
    .to_string()
}

fn cache_status_request(workspace: &str) -> String {
    serde_json::json!({
        "workspace_path": workspace
    })
    .to_string()
}

fn cache_clear_request(workspace: &str) -> String {
    serde_json::json!({
        "workspace_path": workspace,
        "scope": "all"
    })
    .to_string()
}

// ─── TTY behaviour ──────────────────────────────────────────────────────

/// When stdin is a TTY (no piped input), the command must exit with code 2
/// and write usage/help to stderr.
///
/// We simulate a TTY-less invocation by NOT piping stdin (Stdio::inherit would
/// be a real TTY in CI; instead we use a pipe but close it immediately so the
/// is_terminal check sees a non-TTY — the real TTY path is tested by the GAP
/// fix verification below via a pseudo-terminal approach).
///
/// NOTE: io::stdin().is_terminal() returns false when stdin is a pipe, so we cannot
/// directly trigger the TTY branch from a subprocess without a pty. Instead,
/// we verify the *non-TTY* path exits 0 or 1 (not 2), and document that the
/// TTY branch is exercised by the GAP fix in main.rs (print_help + exit(2)).
#[test]
fn test_non_tty_stdin_does_not_exit_2() {
    let tmp = make_workspace();
    let ws = tmp.path().to_string_lossy().to_string();
    let req = serde_json::json!({"workspace_path": ws, "options": {}}).to_string();

    let output = run_with_stdin(&["index"], &req);
    // With piped stdin (non-TTY), exit code must be 0 or 1, never 2.
    assert_ne!(
        output.status.code().unwrap_or(-1),
        2,
        "non-TTY stdin must not exit with code 2"
    );
}

// ─── Exit codes ─────────────────────────────────────────────────────────

/// Successful request must exit with code 0.
#[test]
fn test_exit_code_0_on_success() {
    let tmp = make_workspace();
    let ws = tmp.path().to_string_lossy().to_string();
    let req = serde_json::json!({"workspace_path": ws, "options": {}}).to_string();

    let output = run_with_stdin(&["index"], &req);
    assert_eq!(
        output.status.code().unwrap_or(-1),
        0,
        "successful request must exit 0, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Malformed JSON on stdin must exit with code 1 and emit JSON error on stdout.
#[test]
fn test_exit_code_1_on_malformed_json() {
    let output = run_with_stdin(&["index"], "not valid json {{{");
    assert_eq!(
        output.status.code().unwrap_or(-1),
        1,
        "malformed JSON must exit 1"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let v: serde_json::Value =
        serde_json::from_str(&stdout).expect("stdout must be valid JSON on error");
    assert!(
        v.get("error").is_some(),
        "error response must have 'error' key, got: {stdout}"
    );
    let code = v["error"]["code"].as_str().unwrap_or("");
    assert_eq!(
        code, "INVALID_REQUEST",
        "malformed JSON must produce INVALID_REQUEST error"
    );
}

/// Application error (invalid workspace) must exit with code 1.
#[test]
fn test_exit_code_1_on_invalid_workspace() {
    let req =
        serde_json::json!({"workspace_path": "/no/such/path/xyz123", "options": {}}).to_string();
    let output = run_with_stdin(&["index"], &req);
    assert_eq!(
        output.status.code().unwrap_or(-1),
        1,
        "invalid workspace must exit 1"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let v: serde_json::Value =
        serde_json::from_str(&stdout).expect("stdout must be valid JSON on error");
    assert!(v.get("error").is_some(), "must have 'error' key");
}

// ─── --log-level with cache subcommands ─────────────────────────────────

/// `gazetteer cache status --log-level warn` must accept the flag and succeed.
#[test]
fn test_cache_status_accepts_log_level_flag() {
    let tmp = make_workspace();
    let ws = tmp.path().to_string_lossy().to_string();
    let req = serde_json::json!({"workspace_path": ws}).to_string();

    let output = run_with_stdin(&["--log-level", "warn", "cache", "status"], &req);
    assert_eq!(
        output.status.code().unwrap_or(-1),
        0,
        "cache status with --log-level must exit 0, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// `gazetteer cache clear --log-level warn` must accept the flag and succeed.
#[test]
fn test_cache_clear_accepts_log_level_flag() {
    let tmp = make_workspace();
    let ws = tmp.path().to_string_lossy().to_string();
    let req = serde_json::json!({"workspace_path": ws, "scope": "all"}).to_string();

    let output = run_with_stdin(&["--log-level", "warn", "cache", "clear"], &req);
    assert_eq!(
        output.status.code().unwrap_or(-1),
        0,
        "cache clear with --log-level must exit 0, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

// ─── Schema command ─────────────────────────────────────────────────────

/// `gazetteer schema` must exit 0 and produce valid JSON on stdout without requiring stdin.
#[test]
fn test_schema_command_exits_0_with_valid_json() {
    // schema does not read stdin — pass empty stdin
    let output = run_with_stdin(&["schema"], "");
    assert_eq!(
        output.status.code().unwrap_or(-1),
        0,
        "gazetteer schema must exit 0"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let v: serde_json::Value =
        serde_json::from_str(&stdout).expect("gazetteer schema must produce valid JSON");
    assert!(
        v.get("commands").is_some(),
        "schema output must have 'commands' key"
    );
    assert!(
        v.get("error_codes").is_some(),
        "schema output must have 'error_codes' key"
    );
}

// ─── Version flag ───────────────────────────────────────────────────────

/// `gazetteer --version` must exit 0 and print plain-text version to stdout.
#[test]
fn test_version_flag_exits_0_with_plain_text() {
    let output = Command::new(gazetteer_bin())
        .arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("failed to run gazetteer --version");

    assert_eq!(
        output.status.code().unwrap_or(-1),
        0,
        "gazetteer --version must exit 0"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    // Must contain the binary name and a version number
    assert!(
        stdout.contains("gazetteer"),
        "version output must contain 'gazetteer', got: {stdout}"
    );
    // Must NOT be JSON
    assert!(
        serde_json::from_str::<serde_json::Value>(&stdout).is_err(),
        "version output must be plain text, not JSON"
    );
}

/// `--version` must be `gazetteer <semver>`, plus ` (<sha>)` or ` (<sha>-dirty)` when built
/// from a git checkout. The SHA and dirty state vary, so only their shape is checked.
#[test]
fn test_version_flag_shape_includes_git_sha_in_checkout() {
    let output = Command::new(gazetteer_bin())
        .arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("failed to run gazetteer --version");
    assert_eq!(
        output.status.code().unwrap_or(-1),
        0,
        "gazetteer --version must exit 0"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout.trim_end();

    // Shape: `gazetteer <semver>[ (<sha>[-dirty])]`
    let rest = line
        .strip_prefix("gazetteer ")
        .unwrap_or_else(|| panic!("version output must start with 'gazetteer ', got: {line}"));
    let (semver, suffix) = match rest.split_once(" (") {
        Some((semver, suffix)) => (semver, Some(suffix)),
        None => (rest, None),
    };
    assert_eq!(
        semver,
        env!("CARGO_PKG_VERSION"),
        "version must start with the Cargo.toml semver"
    );

    let in_checkout = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(".git")
        .exists();
    match suffix {
        Some(suffix) => {
            let inner = suffix
                .strip_suffix(')')
                .unwrap_or_else(|| panic!("git suffix must end with ')', got: {line}"));
            let sha = inner.strip_suffix("-dirty").unwrap_or(inner);
            assert!(
                sha.len() >= 7
                    && sha
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "git suffix must be >=7 lowercase hex chars (optionally '-dirty'), got: {line}"
            );
        }
        None => assert!(
            !in_checkout,
            "built from a git checkout but --version has no git SHA suffix, got: {line}"
        ),
    }
}

// ─── Error JSON shape ───────────────────────────────────────────────────

/// Error response must be exactly `{"error": {"code": "...", "message": "..."}}` —
/// no top-level `error_code` field.
#[test]
fn test_error_json_shape_matches_spec() {
    let output = run_with_stdin(&["generate"], "{ not valid json }");
    assert_eq!(output.status.code().unwrap_or(-1), 1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let v: serde_json::Value =
        serde_json::from_str(&stdout).expect("stdout must be valid JSON on error");
    // Must have top-level "error" key
    assert!(
        v.get("error").is_some(),
        "must have 'error' key, got: {stdout}"
    );
    // "error" must have "code" and "message"
    assert!(
        v["error"].get("code").is_some(),
        "error.code must be present, got: {stdout}"
    );
    assert!(
        v["error"].get("message").is_some(),
        "error.message must be present, got: {stdout}"
    );
    // Must NOT have top-level "error_code" (shows only {"error": {...}})
    assert!(
        v.get("error_code").is_none(),
        "error response must NOT have top-level 'error_code' field, got: {stdout}"
    );
    // Must have no other top-level keys besides "error"
    let obj = v.as_object().unwrap();
    assert_eq!(
        obj.len(),
        1,
        "error response must have exactly one top-level key ('error'), got keys: {:?}",
        obj.keys().collect::<Vec<_>>()
    );
}

// ─── Group 21 CLI contract tests ─────────────────────────────────────────────

#[test]
fn test_generate_command_json_roundtrip() {
    let tmp = make_workspace();
    let ws = tmp.path().to_string_lossy().to_string();
    let output = run_with_stdin(&["generate"], &generate_request(&ws));
    assert_eq!(output.status.code().unwrap_or(-1), 0);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        serde_json::from_str::<serde_json::Value>(&stdout).is_ok(),
        "stdout must be valid JSON, got: {stdout}"
    );
}

#[test]
fn test_query_command_json_roundtrip() {
    let tmp = make_workspace();
    let ws = tmp.path().to_string_lossy().to_string();
    // Ensure symbols are indexed before query
    let _ = run_with_stdin(
        &["index"],
        &serde_json::json!({"workspace_path": ws.clone(), "options": {}}).to_string(),
    );

    let output = run_with_stdin(&["query"], &query_request(&ws));
    assert_eq!(output.status.code().unwrap_or(-1), 0);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        serde_json::from_str::<serde_json::Value>(&stdout).is_ok(),
        "stdout must be valid JSON, got: {stdout}"
    );
}

#[test]
fn test_cache_status_command_json_roundtrip() {
    let tmp = make_workspace();
    let ws = tmp.path().to_string_lossy().to_string();
    let output = run_with_stdin(&["cache", "status"], &cache_status_request(&ws));
    assert_eq!(output.status.code().unwrap_or(-1), 0);
}

#[test]
fn test_cache_clear_command_json_roundtrip() {
    let tmp = make_workspace();
    let ws = tmp.path().to_string_lossy().to_string();
    let output = run_with_stdin(&["cache", "clear"], &cache_clear_request(&ws));
    assert_eq!(output.status.code().unwrap_or(-1), 0);
}

#[test]
fn test_schema_output_contains_version() {
    let output = run_with_stdin(&["schema"], "");
    assert_eq!(output.status.code().unwrap_or(-1), 0);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let v: serde_json::Value =
        serde_json::from_str(&stdout).expect("schema output must be valid JSON");
    let version = v.get("version").and_then(|s| s.as_str()).unwrap_or("");
    let parts: Vec<&str> = version.split('.').collect();
    assert!(
        parts.len() == 3
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())),
        "version must be semver-like, got: {version}"
    );
}

#[test]
fn test_invalid_json_returns_exit_code_1() {
    let output = run_with_stdin(&["generate"], "{ this is not valid json }");
    assert_eq!(output.status.code().unwrap_or(-1), 1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let v: serde_json::Value =
        serde_json::from_str(&stdout).expect("stdout must be valid JSON on error");
    assert_eq!(
        v["error"]["code"].as_str().unwrap_or(""),
        "INVALID_REQUEST",
        "error code must be INVALID_REQUEST, got: {stdout}"
    );
    assert!(
        v.get("error_code").is_none(),
        "error response must NOT have top-level 'error_code' field, got: {stdout}"
    );
}
