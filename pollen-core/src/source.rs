//! A source, made available as a directory skills and agents are read from.

use std::future::Future;
use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::config::Repo;

/// A source made available on the local filesystem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Materialized {
    /// Directory the source's files are rooted at.
    pub root: PathBuf,
    /// The commit a git revision resolved to.
    pub resolved: Option<String>,
    /// The skills a `well-known` source selected itself; empty for a source
    /// whose `paths:` select them.
    pub skills: Vec<Fetched>,
}

/// One skill a `well-known` source downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    /// Its name in the index.
    pub name: String,
    /// Where it was unpacked, a directory named after it.
    pub dir: PathBuf,
    /// The digest of the artifact it was unpacked from.
    pub digest: String,
}

/// Makes a `repos:` entry's files available locally.
#[cfg_attr(test, mockall::automock)]
pub trait Materializer {
    /// Fetch or locate `repo`'s files and return where they live.
    fn materialize(&self, repo: &Repo) -> impl Future<Output = Result<Materialized>>;
}

/// Resolve `relative` under `root`, refusing anything that escapes it.
///
/// # Errors
///
/// When either path cannot be canonicalised, or the result leaves `root`.
pub(crate) fn contained_join(root: &Path, relative: &Path) -> Result<PathBuf> {
    let joined = root.join(relative);
    let canonical_root = root.canonicalize()?;
    let canonical = joined.canonicalize()?;
    anyhow::ensure!(
        canonical.starts_with(&canonical_root),
        "{} escapes the source root {}",
        relative.display(),
        root.display()
    );
    Ok(canonical)
}

/// `path` relative to `base`, joined with `/` whatever the platform.
///
/// This is the form `exclude` patterns match, the state file records, and the
/// checksum hashes, so none of them depends on the machine that produced it.
#[must_use]
pub fn relative_slug(base: &Path, path: &Path) -> String {
    path.strip_prefix(base)
        .unwrap_or(path)
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// The name of the repository at `url`: its last path segment without
/// `.git`, the directory `git clone` creates. A URL ending in `/.git` names
/// the directory holding it. `None` when the URL has none.
#[must_use]
pub fn repository_name(url: &str) -> Option<&str> {
    let url = url.trim_end_matches(['/', '\\']);
    let name = url
        .strip_suffix(".git")
        .unwrap_or(url)
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\', ':'])
        .next()?;
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_a_repository_after_the_last_segment_of_its_url() {
        for (url, name) in [
            ("https://github.com/unclebob/ub-mode.git", Some("ub-mode")),
            ("https://github.com/unclebob/ub-mode", Some("ub-mode")),
            ("https://github.com/unclebob/ub-mode/", Some("ub-mode")),
            ("git@github.com:unclebob/ub-mode.git", Some("ub-mode")),
            ("git@host:ub-mode.git", Some("ub-mode")),
            ("/srv/git/ub-mode.git", Some("ub-mode")),
            ("/srv/ub-mode/.git", Some("ub-mode")),
            ("file:///srv/ub-mode/.git/", Some("ub-mode")),
            (r"C:\repos\ub-mode", Some("ub-mode")),
            ("", None),
        ] {
            assert_eq!(repository_name(url), name, "{url}");
        }
    }

    #[test]
    fn a_relative_slug_uses_forward_slashes_on_every_platform() {
        let root = Path::new("root");

        assert_eq!(
            relative_slug(root, &root.join("nested").join("demo")),
            "nested/demo"
        );
    }
}
