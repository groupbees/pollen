//! pollen for a WebAssembly host. The host mounts the filesystem and fetches
//! the sources; `pollen-core` decides, verifies and deploys.
//!
//! A run never waits for the host. It lists what it still needs and ends, and
//! the host runs it again with the answers, so an asynchronous host such as a
//! browser needs no way to suspend WebAssembly. Nothing is written until every
//! source is there.

mod request;
mod response;
mod sources;

use std::path::{Component, Path};

use anyhow::{Context as _, Result, bail};
use pollen_core::config::{Client, Config, Scope, UserDirs};
use pollen_core::plan::{self, Allow};
use pollen_core::update::{UpdateOptions, directories, update};

pub use request::{Checkout, Command, Download, Request, Sources};
pub use response::{Change, Directory, Needed, Problem, Response, Selected};
use sources::Supplied;

/// Run the JSON `request` with the user's directories in `user`.
#[must_use]
pub fn answer(request: &str, user: &UserDirs) -> Response {
    serde_json::from_str(request)
        .context("the request is invalid")
        .and_then(|request| run(&request, user))
        .unwrap_or_else(|error| Response::Failed {
            error: format!("{error:#}"),
        })
}

/// # Errors
///
/// When the config cannot be loaded, a directory depends on a home directory
/// `user` does not have, the host's answers are not what was asked for, or
/// the command itself fails.
pub fn run(request: &Request, user: &UserDirs) -> Result<Response> {
    let config = Config::load(&request.config)?;
    let scope = Scope::new(
        &request.targets,
        &Client::expand(&request.clients),
        request.global,
        user,
    );
    check_home(&config, &scope)?;

    let supplied = Supplied::new(&config, request);
    let missing = supplied.missing()?;
    if !missing.is_empty() {
        return Ok(Response::Missing { sources: missing });
    }
    let materializer = supplied.materializer()?;
    let allow = Allow {
        hidden_characters: request.allow_hidden_characters,
    };

    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    match request.command {
        Command::Update => {
            let options = UpdateOptions {
                dry_run: request.dry_run,
                force: request.force,
                allow,
            };
            let report = runtime.block_on(update(&config, &scope, &materializer, options))?;
            Ok(Response::updated(&report, request.dry_run))
        }
        Command::Validate => {
            let plan = runtime.block_on(plan::build(&config, &scope, &materializer, allow))?;
            Ok(Response::validated(&plan))
        }
    }
}

/// Refuse a run whose directories start with a `~` nothing expands: the core
/// leaves it as written, and would deploy into a directory of that name.
fn check_home(config: &Config, scope: &Scope) -> Result<()> {
    let unresolved = |dir: &Path| dir.components().next() == Some(Component::Normal("~".as_ref()));
    if let Some((dir, _)) = directories(config, scope)
        .into_iter()
        .find(|(dir, _)| unresolved(dir))
    {
        bail!(
            "{} is in the home directory, which this host does not name; set HOME",
            dir.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
