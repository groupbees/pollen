use anyhow::Result;
use pollen_core::update::{Report, UpdateOptions, update};

use crate::cli::Options;
use crate::command::{Allow, Context};

/// # Errors
///
/// When the config cannot be loaded, or the update itself fails.
pub async fn run(options: &Options, dry_run: bool, force: bool, allow: Allow) -> Result<()> {
    print!("{}", report(options, dry_run, force, allow).await?);
    Ok(())
}

/// Load the config `options` name and update every directory it deploys into.
///
/// # Errors
///
/// When the config cannot be loaded, or the update itself fails.
pub async fn report(options: &Options, dry_run: bool, force: bool, allow: Allow) -> Result<Report> {
    let context = Context::open(options)?;
    let fetcher = context.fetcher(options, allow);
    update(
        &context.config,
        &context.scope,
        &fetcher,
        UpdateOptions {
            dry_run,
            force,
            allow: allow.content,
        },
    )
    .await
}
