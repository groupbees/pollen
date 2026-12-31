//! One run: a JSON request on stdin, a JSON response on stdout, logs on
//! stderr.

use std::process::ExitCode;

use pollen_core::config::UserDirs;
use pollen_wasm::Response;

fn main() -> ExitCode {
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing_subscriber::filter::LevelFilter::WARN)
        .with_ansi(false)
        .with_writer(std::io::stderr);
    subscriber.init();

    // A WASI host passes these as it would to any program; an empty `HOME`
    // names no directory.
    let user = UserDirs {
        home: std::env::var_os("HOME")
            .filter(|home| !home.is_empty())
            .map(Into::into),
        xdg_config_home: std::env::var_os("XDG_CONFIG_HOME"),
    };
    let response = match std::io::read_to_string(std::io::stdin()) {
        Ok(request) => pollen_wasm::answer(&request, &user),
        Err(error) => Response::Failed {
            error: format!("cannot read the request: {error}"),
        },
    };
    if let Err(error) = serde_json::to_writer(std::io::stdout(), &response) {
        eprintln!("Error: cannot write the response: {error}");
        return ExitCode::FAILURE;
    }
    match response {
        Response::Failed { .. } => ExitCode::FAILURE,
        _ => ExitCode::SUCCESS,
    }
}
