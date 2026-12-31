//! The sources the host fetched, checked and handed to the core.

use std::future::{Future, ready};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use pollen_core::config::{Config, IndexSelection, Repo, is_commit_id};
use pollen_core::source::{Fetched, Materialized, Materializer};
use pollen_core::well_known::{
    Artifact, Entry, INDEX_PATH, Index, MAX_ARTIFACT_BYTES, MAX_INDEX_BYTES,
};
use tempfile::TempDir;
use url::Url;

use crate::request::{Checkout, Download, Request, Sources};
use crate::response::Needed;

/// What the host answered so far, for the sources of one config.
pub struct Supplied<'a> {
    config: &'a Config,
    sources: &'a Sources,
    unpack_dir: Option<&'a Path>,
}

impl<'a> Supplied<'a> {
    pub fn new(config: &'a Config, request: &'a Request) -> Self {
        Self {
            config,
            sources: &request.sources,
            unpack_dir: request.unpack_dir.as_deref(),
        }
    }

    /// What the host still has to fetch, each once. The artifacts of a
    /// `well-known` source are known only once its index is there.
    ///
    /// # Errors
    ///
    /// When an index cannot be read, or a selection does not match it.
    pub fn missing(&self) -> Result<Vec<Needed>> {
        let mut missing = Vec::new();
        for repo in &self.config.repos {
            let needed = self
                .needed(repo)
                .with_context(|| format!("cannot make {} available", repo.label()))?;
            for needed in needed {
                if !missing.contains(&needed) {
                    missing.push(needed);
                }
            }
        }
        Ok(missing)
    }

    fn needed(&self, repo: &Repo) -> Result<Vec<Needed>> {
        match repo {
            Repo::Local { .. } => Ok(Vec::new()),
            Repo::Git {
                url,
                revision,
                release,
                ..
            } => Ok(match self.checkout(url, revision) {
                Some(_) => Vec::new(),
                None => vec![Needed::Git {
                    url: url.clone(),
                    revision: revision.clone(),
                    release: release.clone(),
                }],
            }),
            Repo::WellKnown { origin, skills, .. } => {
                let index_url = index_url(origin);
                let Some(download) = self.download(&index_url) else {
                    return Ok(vec![Needed::Download {
                        url: index_url,
                        max_bytes: MAX_INDEX_BYTES,
                    }]);
                };
                let index = read_index(download)?;
                let mut needed = Vec::new();
                for entry in index.select(skills)? {
                    let url = artifact_url(&index, entry)?;
                    if self.download(&url).is_none() {
                        needed.push(Needed::Download {
                            url,
                            max_bytes: MAX_ARTIFACT_BYTES,
                        });
                    }
                }
                Ok(needed)
            }
        }
    }

    /// The [`Materializer`] of a run nothing is missing for.
    ///
    /// # Errors
    ///
    /// When the config has a `well-known` source and the request no usable
    /// `unpackDir`.
    pub fn materializer(&self) -> Result<Answers<'_>> {
        let well_known = |repo: &Repo| matches!(repo, Repo::WellKnown { .. });
        let unpacked = if self.config.repos.iter().any(well_known) {
            let parent = self
                .unpack_dir
                .context("a `well-known` source needs `unpackDir`, a directory to unpack into")?;
            let unpacked = tempfile::Builder::new()
                .prefix(".pollen-unpacked-")
                .tempdir_in(parent)
                .with_context(|| format!("cannot write into {}", parent.display()))?;
            Some(unpacked)
        } else {
            None
        };
        Ok(Answers {
            supplied: self,
            unpacked,
        })
    }

    fn checkout(&self, url: &str, revision: &str) -> Option<&Checkout> {
        self.sources
            .git
            .iter()
            .find(|checkout| checkout.url == url && checkout.revision == revision)
    }

    fn download(&self, url: &str) -> Option<&Download> {
        self.sources
            .downloads
            .iter()
            .find(|download| download.url == url)
    }
}

/// The host's answers as a [`Materializer`]. The artifacts it unpacks are
/// deleted when it is dropped.
pub struct Answers<'a> {
    supplied: &'a Supplied<'a>,
    unpacked: Option<TempDir>,
}

impl Materializer for Answers<'_> {
    fn materialize(&self, repo: &Repo) -> impl Future<Output = Result<Materialized>> {
        ready(self.locate(repo))
    }
}

impl Answers<'_> {
    fn locate(&self, repo: &Repo) -> Result<Materialized> {
        match repo {
            Repo::Local { .. } => Ok(Materialized {
                root: self.supplied.config.base_dir.clone(),
                resolved: None,
                skills: Vec::new(),
            }),
            Repo::Git { url, revision, .. } => {
                let checkout = self
                    .supplied
                    .checkout(url, revision)
                    .context("the host did not fetch it")?;
                check_commit(checkout)?;
                Ok(Materialized {
                    root: checkout.root.clone(),
                    resolved: Some(checkout.commit.clone()),
                    skills: Vec::new(),
                })
            }
            Repo::WellKnown { origin, skills, .. } => self.unpack(origin, skills),
        }
    }

    fn unpack(&self, origin: &str, selection: &IndexSelection) -> Result<Materialized> {
        let root = self
            .unpacked
            .as_ref()
            .context("there is no directory to unpack into")?
            .path();
        let index = read_index(self.fetched(&index_url(origin))?)?;
        let mut skills = Vec::new();
        for entry in index.select(selection)? {
            let dir = self
                .artifact(&index, entry, root)
                .with_context(|| format!("cannot install `{}` from {origin}", entry.name))?;
            skills.push(Fetched {
                name: entry.name.clone(),
                dir,
                digest: entry.digest.clone(),
            });
        }
        Ok(Materialized {
            root: root.to_path_buf(),
            resolved: None,
            skills,
        })
    }

    /// The skill directory of `entry`, unpacked once per digest and name.
    fn artifact(&self, index: &Index, entry: &Entry, root: &Path) -> Result<PathBuf> {
        let dir = root
            .join(entry.digest.trim_start_matches("sha256:"))
            .join(&entry.name);
        if dir.exists() {
            return Ok(dir);
        }
        let download = self.fetched(&artifact_url(index, entry)?)?;
        let bytes = read(download)?;
        let url = final_url(download)?;
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("cannot create {}", dir.display()))?;
        entry.unpack(
            &Artifact {
                bytes: &bytes,
                content_type: download.content_type.as_deref().map(media_type),
                url: &url,
            },
            &dir,
        )?;
        Ok(dir)
    }

    fn fetched(&self, url: &str) -> Result<&Download> {
        self.supplied
            .download(url)
            .with_context(|| format!("the host did not download {url}"))
    }
}

/// Refuse a checkout whose commit is not one, or not the one its revision
/// names: the commit is what the state file records as deployed.
fn check_commit(checkout: &Checkout) -> Result<()> {
    let Checkout {
        url,
        revision,
        commit,
        ..
    } = checkout;
    if !is_commit_id(commit) {
        bail!("the host resolved {url}@{revision} to `{commit}`, which is not a full commit id");
    }
    if is_commit_id(revision) && !revision.eq_ignore_ascii_case(commit) {
        bail!("the host fetched commit {commit} of {url} instead of {revision}");
    }
    Ok(())
}

fn index_url(origin: &str) -> String {
    format!("{origin}{INDEX_PATH}")
}

fn artifact_url(index: &Index, entry: &Entry) -> Result<String> {
    let url = index
        .url
        .join(&entry.url)
        .with_context(|| format!("`{}` is not a valid URL", entry.url))?;
    Ok(url.into())
}

fn read_index(download: &Download) -> Result<Index> {
    let body = String::from_utf8(read(download)?)
        .with_context(|| format!("{} is not UTF-8", download.url))?;
    Index::parse(&body, final_url(download)?)
}

fn read(download: &Download) -> Result<Vec<u8>> {
    std::fs::read(&download.path)
        .with_context(|| format!("cannot read the download {}", download.path.display()))
}

fn final_url(download: &Download) -> Result<Url> {
    let url = download.final_url.as_ref().unwrap_or(&download.url);
    Url::parse(url).with_context(|| format!("`{url}` is not a valid URL"))
}

/// A `Content-Type` without its parameters.
fn media_type(header: &str) -> &str {
    header.split(';').next().unwrap_or(header).trim()
}
