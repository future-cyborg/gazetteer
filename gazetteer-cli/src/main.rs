use clap::{CommandFactory, Parser};
use gazetteer_cli::{CacheAction, Cli, Commands, build_schema};
use gazetteer_core::service::{
    ErrorCode, ErrorResponse, service_clear_cache, service_generate_map, service_get_cache_status,
    service_index_repository, service_query_symbols,
};
use serde::de::DeserializeOwned;
use std::io::{self, IsTerminal, Read, Write};
use tracing_subscriber::{EnvFilter, fmt};

fn main() {
    let cli = Cli::parse();

    // Initialize tracing
    let filter = EnvFilter::try_new(&cli.log_level).unwrap_or_else(|_| EnvFilter::new("warn"));
    fmt()
        .with_env_filter(filter)
        .with_writer(io::stderr)
        .json()
        .flatten_event(true)
        .init();

    let exit_code = run(cli);
    std::process::exit(exit_code);
}

fn run(cli: Cli) -> i32 {
    match cli.command {
        Commands::Schema => {
            let schema = build_schema();
            let line = serde_json::to_string_pretty(&schema).unwrap();
            finish_write(write_stdout_line(&line), 0)
        }
        Commands::Generate => dispatch(service_generate_map),
        Commands::Index => dispatch(service_index_repository),
        Commands::Query => dispatch(service_query_symbols),
        Commands::Cache {
            action: CacheAction::Status,
        } => dispatch(service_get_cache_status),
        Commands::Cache {
            action: CacheAction::Clear,
        } => dispatch(service_clear_cache),
    }
}

fn dispatch<Req, Resp>(service_fn: impl FnOnce(Req) -> Result<Resp, ErrorResponse>) -> i32
where
    Req: DeserializeOwned,
    Resp: serde::Serialize,
{
    let input = match read_stdin_or_exit() {
        Ok(input) => input,
        Err(err) => return emit_error(err),
    };
    match serde_json::from_str::<Req>(&input) {
        Err(e) => emit_error(ErrorResponse::new(ErrorCode::InvalidRequest, e.to_string())),
        Ok(req) => match service_fn(req) {
            Ok(resp) => emit_ok(&resp),
            Err(e) => emit_error(e),
        },
    }
}

fn read_stdin_or_exit() -> Result<String, ErrorResponse> {
    if io::stdin().is_terminal() {
        let mut cmd = Cli::command();
        let _ = cmd.write_help(&mut io::stderr());
        eprintln!();
        std::process::exit(2);
    }
    read_request(io::stdin().lock())
}

/// Reads the whole request from `reader`.
///
/// A failing read is an `IO_ERROR`, never silently treated as empty input.
/// Bytes that are not valid UTF-8 are malformed input, so they are an
/// `INVALID_REQUEST` naming the real problem.
fn read_request<R: Read>(mut reader: R) -> Result<String, ErrorResponse> {
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).map_err(|e| {
        ErrorResponse::new(
            ErrorCode::IoError,
            format!("failed to read request from stdin: {e}"),
        )
    })?;
    String::from_utf8(bytes).map_err(|_| {
        ErrorResponse::new(
            ErrorCode::InvalidRequest,
            "request on stdin is not valid UTF-8",
        )
    })
}

/// Writes one line to stdout and flushes it.
fn write_stdout_line(line: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}")?;
    out.flush()
}

/// Maps the result of writing a response to the process exit code.
///
/// A broken pipe means the reader closed stdout early (e.g. `gazetteer ... | head`).
/// Nobody is left to receive the output, so the command stops quietly with the
/// code it had already determined. Any other write failure is logged and exits 1.
fn finish_write(result: io::Result<()>, exit_code: i32) -> i32 {
    match result {
        Ok(()) => exit_code,
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => exit_code,
        Err(e) => {
            tracing::error!(error = %e, "failed to write response to stdout");
            1
        }
    }
}

/// Emits a success response on stdout. Exit 0 unless the write fails.
fn emit_ok<T: serde::Serialize>(value: &T) -> i32 {
    let line = serde_json::to_string(value).unwrap();
    finish_write(write_stdout_line(&line), 0)
}

/// Emits an application error on stdout. Exit 1 unless the write fails.
fn emit_error(err: ErrorResponse) -> i32 {
    let line = serde_json::to_string(&err).unwrap();
    finish_write(write_stdout_line(&line), 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    /// A reader whose every read fails, standing in for a broken stdin.
    struct FailingReader;

    impl Read for FailingReader {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("simulated stdin failure"))
        }
    }

    #[test]
    fn read_request_surfaces_io_failure_as_io_error() {
        let err = read_request(FailingReader).expect_err("read failure must not be Ok");
        let v = serde_json::to_value(&err).unwrap();
        assert_eq!(v["error"]["code"], "IO_ERROR");
        assert!(
            v["error"]["message"]
                .as_str()
                .unwrap()
                .contains("simulated stdin failure")
        );
    }

    #[test]
    fn read_request_returns_input_on_success() {
        let input = read_request(&b"{\"a\":1}"[..]).unwrap();
        assert_eq!(input, "{\"a\":1}");
    }
}
