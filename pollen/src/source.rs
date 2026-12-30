//! Turning a `repos:` entry into a directory on disk that skills can be read from.

pub mod archive;
pub mod git;
pub mod well_known;

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use pollen_core::config::Repo;
use pollen_core::source::{Materialized, Materializer};
use well_known::{CredentialsFile, WellKnown};

/// The production [`Materializer`]: a git cache, `well-known` origins, and
/// the config's own directory.
#[derive(Debug, Clone)]
pub struct Fetcher {
    base_dir: PathBuf,
    cache_dir: PathBuf,
    offline: bool,
    allow_unpublished: bool,
    well_known: Arc<WellKnown>,
}

impl Fetcher {
    /// Build a fetcher rooted at the config file's directory.
    #[must_use]
    pub fn new(
        base_dir: PathBuf,
        cache_dir: PathBuf,
        offline: bool,
        credentials: CredentialsFile,
    ) -> Self {
        let well_known = Arc::new(WellKnown::new(cache_dir.clone(), offline, credentials));
        Self {
            base_dir,
            cache_dir,
            offline,
            allow_unpublished: false,
            well_known,
        }
    }

    /// Deploy a git source pinned to a commit no tag or branch of its
    /// repository holds, with a warning, instead of refusing it. A comment naming another release than
    /// the commit's is refused all the same.
    #[must_use]
    pub const fn allow_unpublished_revisions(mut self, allow: bool) -> Self {
        self.allow_unpublished = allow;
        self
    }
}

impl Materializer for Fetcher {
    fn materialize(&self, repo: &Repo) -> impl Future<Output = Result<Materialized>> {
        let base_dir = self.base_dir.clone();
        let cache_dir = self.cache_dir.clone();
        let offline = self.offline;
        let allow_unpublished = self.allow_unpublished;
        let well_known = Arc::clone(&self.well_known);
        let repo = repo.clone();

        async move {
            match &repo {
                Repo::Local { .. } => Ok(Materialized {
                    root: base_dir,
                    resolved: None,
                    skills: Vec::new(),
                }),
                Repo::Git {
                    url,
                    revision,
                    release,
                    ..
                } => {
                    git::checkout(
                        url,
                        revision,
                        release.as_deref(),
                        &cache_dir,
                        offline,
                        allow_unpublished,
                    )
                    .await
                }
                Repo::WellKnown { .. } => well_known.materialize(&repo).await,
            }
        }
    }
}

/// The default cache root: the platform cache directory through [`dirs`]
/// (`XDG_CACHE_HOME` on Linux, `%LOCALAPPDATA%` on Windows).
#[must_use]
pub fn default_cache_dir() -> PathBuf {
    dirs::cache_dir().map_or_else(
        || PathBuf::from(".pollen-cache"),
        |cache| cache.join("pollen"),
    )
}
