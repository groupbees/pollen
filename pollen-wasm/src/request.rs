//! What the host asks for, and the sources it fetched.

use std::path::PathBuf;

use pollen_core::config::ClientChoice;
use serde::Deserialize;

/// One run. Every path is one of the filesystem the host mounts.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
// One field per option, mirroring the CLI's flags.
#[allow(clippy::struct_excessive_bools)]
pub struct Request {
    pub command: Command,
    /// The config file.
    #[serde(default = "default_config")]
    pub config: PathBuf,
    /// Directories replacing the destination of every entry, as `--target`.
    #[serde(default)]
    pub targets: Vec<PathBuf>,
    /// The only clients to deploy for, as `--client`.
    #[serde(default)]
    pub clients: Vec<ClientChoice>,
    /// Deploy into the user's client directories, under `HOME`. It does not
    /// change which config is read.
    #[serde(default)]
    pub global: bool,
    /// Report what `update` would change without writing it.
    #[serde(default)]
    pub dry_run: bool,
    /// Let `update` take over what pollen did not install, or another config
    /// manages.
    #[serde(default)]
    pub force: bool,
    /// Take skills and agents whose files hold invisible characters.
    #[serde(default)]
    pub allow_hidden_characters: bool,
    /// An existing directory where the artifacts of `well-known` sources are
    /// unpacked for the time of the run; needed only when the config has some.
    #[serde(default)]
    pub unpack_dir: Option<PathBuf>,
    /// What the host fetched so far.
    #[serde(default)]
    pub sources: Sources,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Command {
    /// Bring every directory in line with the config.
    Update,
    /// Check every selected skill and agent, and write nothing.
    Validate,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sources {
    #[serde(default)]
    pub git: Vec<Checkout>,
    #[serde(default)]
    pub downloads: Vec<Download>,
}

/// The files of a git source at its revision.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkout {
    /// The `url` asked for.
    pub url: String,
    /// The `revision` asked for.
    pub revision: String,
    /// The directory holding the files.
    pub root: PathBuf,
    /// The full id of the commit the revision resolved to.
    pub commit: String,
}

/// The body of a URL.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Download {
    /// The `url` asked for.
    pub url: String,
    /// The file holding the body.
    pub path: PathBuf,
    /// The URL the body came from after redirects, when it is another one.
    #[serde(default)]
    pub final_url: Option<String>,
    /// The `Content-Type` header.
    #[serde(default)]
    pub content_type: Option<String>,
}

fn default_config() -> PathBuf {
    PathBuf::from("pollen.yaml")
}
