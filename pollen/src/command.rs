pub mod autoupdate;
pub mod list;
pub mod migrate;
pub mod outdated;
pub mod schema;
pub mod show;
pub mod update;
pub mod validate;
mod yaml_lines;

use std::path::{Path, PathBuf};

use pollen_core::config::{Config, Scope};
use pollen_core::state::Kind;
use pollen_core::update::directories;

use crate::cli::Options;
use crate::source::Fetcher;
use crate::user_dirs;

/// The checks a run relaxes, each one for sources the user trusts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Allow {
    /// Take skills and agents whose files hold invisible characters, with a
    /// warning for each.
    pub hidden_characters: bool,
    /// Take git sources pinned to a commit no tag or branch of theirs holds,
    /// with a warning for each.
    pub unpublished_revisions: bool,
}

/// Everything a subcommand needs, resolved from the CLI and the config file.
pub struct Context {
    pub config: Config,
    /// How the entries' destinations resolve to directories in this run.
    pub scope: Scope,
}

impl Context {
    /// Load the config and resolve the scope of the run.
    ///
    /// # Errors
    ///
    /// When the config file cannot be read, parsed or validated.
    pub fn open(options: &Options) -> anyhow::Result<Self> {
        Self::open_at(options, &options.config_path())
    }

    /// Load a named config file and resolve the scope of the run.
    ///
    /// # Errors
    ///
    /// When the config file cannot be read, parsed or validated.
    pub fn open_at(options: &Options, config_path: &Path) -> anyhow::Result<Self> {
        let config = Config::load(config_path)?;
        let scope = Scope::new(
            &options.targets,
            &options.clients(),
            options.global,
            &user_dirs::current(),
        );
        tracing::debug!(
            scope = ?scope,
            config = %config_path.display(),
            "resolved"
        );
        Ok(Self { config, scope })
    }

    /// Every directory a run visits, with what it holds: see
    /// [`directories`].
    #[must_use]
    pub fn directories(&self) -> Vec<(PathBuf, Kind)> {
        directories(&self.config, &self.scope)
    }

    #[must_use]
    pub fn fetcher(&self, options: &Options, allow: Allow) -> Fetcher {
        Fetcher::new(
            self.config.base_dir.clone(),
            options.cache_dir(),
            options.offline,
            options.credentials_file(),
        )
        .allow_unpublished_revisions(allow.unpublished_revisions)
    }
}
