//! Parse CLI requests, handle local commands, then load credentials for remote execution.

#[macro_use]
#[path = "slopctl/stdout.rs"]
mod stdout;

#[path = "../shared/cli_completions.rs"]
mod cli_completions;

#[path = "../shared/cli_styles.rs"]
mod cli_styles;

#[path = "slopctl/cleartext.rs"]
mod cleartext;
#[path = "slopctl/cli.rs"]
mod cli;
#[path = "slopctl/commands/mod.rs"]
mod commands;
#[path = "slopctl/endpoints.rs"]
mod endpoints;
#[path = "slopctl/format.rs"]
mod format;
#[path = "slopctl/http.rs"]
mod http;
#[path = "slopctl/logs/mod.rs"]
mod logs;
#[path = "../shared/mod.rs"]
mod shared;
#[cfg(test)]
#[path = "../test_http.rs"]
mod test_http;
#[cfg(test)]
#[path = "slopctl/tests.rs"]
mod tests;

use clap::builder::StyledStr;
use cli::Command;
use logs::run_logs;
use std::process::ExitCode;
use std::time::Duration;

const HOST: &str = shared::protocol::HOST_IDENTITY;
const TASK_WAIT_INTERVAL: Duration = Duration::from_secs(1);

/// Usage errors exit 2, like Clap, to tell them from daemon refusals.
enum Failure {
    Usage(StyledStr),
    Run(StyledStr),
    /// A command's own exit status (`decision wait`, `task wait`).
    Status(u8, StyledStr),
}

impl<T: Into<StyledStr>> From<T> for Failure {
    fn from(error: T) -> Self {
        Self::Run(error.into())
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Usage(e)) => {
            if e.to_string().starts_with("error:") {
                anstream::eprint!("{}", e.ansi());
            } else {
                anstream::eprintln!("slopctl: {}", e.ansi());
            }
            ExitCode::from(2)
        }
        Err(Failure::Run(e)) => {
            anstream::eprintln!("slopctl: {}", e.ansi());
            ExitCode::FAILURE
        }
        Err(Failure::Status(status, e)) => {
            anstream::eprintln!("slopctl: {}", e.ansi());
            ExitCode::from(status)
        }
    }
}

fn run() -> Result<(), Failure> {
    let cli::Parsed {
        command,
        mode,
        endpoint: named_endpoint,
        json,
    } = cli::parse_with_project(
        std::env::args().skip(1).collect(),
        commands::task_id_from_env().as_deref(),
        std::env::var("SLOPWORLD_PROJECT").ok().as_deref(),
    )
    .map_err(Failure::Usage)?;
    let command = match command {
        Command::Help { usage } => {
            stdout::write_styled(&usage.ansi().to_string());
            return Ok(());
        }
        Command::Completions { script } => {
            out!("{script}");
            return Ok(());
        }
        Command::EndpointAdd { name, url } => {
            return Ok(endpoints::register(mode, &name, url.as_deref())?);
        }
        Command::EndpointList => return Ok(endpoints::print_list(mode)?),
        Command::Paths { name } => {
            let path = mode.query(&name, named_endpoint.as_deref())?;
            if json {
                outln!(
                    "{}",
                    serde_json::to_string(&path).map_err(|error| error.to_string())?
                );
            } else {
                outln!("{}", path.display());
            }
            return Ok(());
        }
        // Local logs remain available without daemon credentials or connectivity.
        Command::Logs { options } => return Ok(run_logs(options, json)?),
        Command::Remote(command) => command,
    };

    let endpoint = http::load_endpoint(mode, named_endpoint.as_deref())?;
    // Use the host identity when SLOPWORLD_SESSION is absent or empty.
    // This lets users read the host inbox without specifying an identity.
    let session = std::env::var("SLOPWORLD_SESSION")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| HOST.to_string());

    command
        .execute(&endpoint, &session, json)
        .map_err(|exit| Failure::Status(exit.status, exit.message.into()))
}
