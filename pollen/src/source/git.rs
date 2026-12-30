//! The git side of materialization: a per-revision checkout under the cache.

use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use pollen_core::config::is_commit_id;
use pollen_core::source::Materialized;
use pollen_core::version::{RemoteTag, Version, parse_ls_remote};
use sha2::{Digest, Sha256};
use tokio::process::Command;

/// Check `revision` of `url` out into the cache, and say where it landed.
///
/// A commit id must have been published on `url`: the commit of one of its
/// tags (of the tag `release` names, when there is one; see
/// [`verify_release`]), or else in the history of one of its branches.
/// `allow_unpublished` turns a commit published nowhere into a warning.
/// Offline, nothing is asked of the remote, so nothing is checked.
///
/// # Errors
///
/// When `git` is missing, the fetch fails, the revision names nothing, or a
/// commit id is not the release it should be.
pub async fn checkout(
    url: &str,
    revision: &str,
    release: Option<&str>,
    cache_dir: &Path,
    offline: bool,
    allow_unpublished: bool,
) -> Result<Materialized> {
    let repo_dir = cache_dir.join("repos").join(cache_key(url, revision));
    tokio::fs::create_dir_all(&repo_dir)
        .await
        .with_context(|| format!("cannot create the cache directory {}", repo_dir.display()))?;

    if !repo_dir.join(".git").exists() {
        git(&repo_dir, &["init", "--quiet"]).await?;
    }
    if git(&repo_dir, &["remote", "set-url", "origin", url])
        .await
        .is_err()
    {
        git(&repo_dir, &["remote", "add", "origin", url]).await?;
    }

    let fetched = if offline {
        tracing::debug!(%url, %revision, "offline, using the cached checkout");
        Fetch::Skipped
    } else {
        if is_commit_id(revision) {
            // Before the fetch, so the objects of a commit that fails the
            // check never reach the cache.
            let tags = git(&repo_dir, &["ls-remote", "--tags", "origin"])
                .await
                .with_context(|| format!("cannot list the tags of {url}"))?;
            if !verify_release(url, revision, release, &parse_ls_remote(&tags))?
                && !on_a_branch(url, revision, cache_dir).await?
            {
                unpublished(url, revision, allow_unpublished)?;
            }
        }
        fetch(&repo_dir, revision).await?
    };

    let commit = resolve(&repo_dir, revision, fetched)
        .await
        .with_context(|| {
            if offline {
                format!("`{revision}` is not in the cache for {url}; drop --offline to fetch it")
            } else {
                format!("`{revision}` does not name a commit, tag or branch in {url}")
            }
        })?;

    if !offline && !is_commit_id(revision) && names_a_branch(&repo_dir, revision).await {
        tracing::warn!(
            "{url}: `{revision}` is a branch, so each update deploys whatever it points to now; pin a tag or a commit"
        );
    }

    git(
        &repo_dir,
        &["checkout", "--quiet", "--force", "--detach", &commit],
    )
    .await?;
    git(&repo_dir, &["clean", "--quiet", "-ffd"]).await?;
    tracing::debug!(%url, %revision, %commit, path = %repo_dir.display(), "checked out");

    Ok(Materialized {
        root: repo_dir,
        resolved: Some(commit),
        skills: Vec::new(),
    })
}

/// Whether a tag of `url` vouches for commit `revision`: `true` when one of
/// its `tags` points to it, `false` when none does.
///
/// GitHub serves the objects of every fork through the URL of the repository
/// forked, so a commit pushed to a fork alone fetches as if it were the
/// origin's (an "impostor commit"). A fork's tags and branches are not the
/// origin's, though: a commit one of the origin's tags points to was
/// published there.
///
/// # Errors
///
/// When `release`, the version the `revision:` line's comment names, is no
/// tag of `url` or a tag of another commit: the comment would vouch for a
/// commit it does not name.
pub fn verify_release(
    url: &str,
    revision: &str,
    release: Option<&str>,
    tags: &[RemoteTag],
) -> Result<bool> {
    let points_here = |tag: &&RemoteTag| tag.commit.eq_ignore_ascii_case(revision);

    let Some(release) = release else {
        return Ok(tags.iter().any(|tag| points_here(&tag)));
    };
    let wanted = Version::parse(release);
    let named = tags.iter().find(|tag| tag.name == release).or_else(|| {
        tags.iter()
            .find(|tag| wanted.is_some() && Version::parse(&tag.name) == wanted)
    });
    match named {
        Some(tag) if points_here(&tag) => Ok(true),
        Some(tag) => bail!(
            "{url}: `revision: {revision}` says `{release}`, but `{}` is commit {}; pin the commit of the release you mean (`pollen autoupdate --freeze` writes it), or correct the comment",
            tag.name,
            tag.commit
        ),
        None => bail!(
            "{url}: `revision: {revision}` says `{release}`, but {url} has no such tag; pin the commit of one of its releases (`pollen autoupdate --freeze` writes it), or correct the comment"
        ),
    }
}

/// What to do with a commit published on no tag nor branch of `url`: refuse
/// it, or with `allow` deploy it with a warning.
///
/// # Errors
///
/// When `allow` is not set.
pub fn unpublished(url: &str, revision: &str, allow: bool) -> Result<()> {
    if allow {
        tracing::warn!(
            "{url}: no tag or branch holds `{revision}`, so nothing shows it was published there; deploying it anyway"
        );
        return Ok(());
    }
    bail!(
        "{url}: no tag or branch holds `{revision}`, so nothing shows it was published there: GitHub serves a commit pushed to a fork through the URL of the repository forked. Pin a commit of the repository, preferably a release with its tag in a comment (`revision: <sha>  # v1.2.3`; `pollen autoupdate --freeze` writes it), or pass --allow-unpublished-revision for a commit you have checked"
    )
}

/// Whether commit `revision` is in the history of a branch of `url`.
///
/// The branches are fetched without their trees or files (`--filter=tree:0`)
/// into a bare repository kept per remote under the cache, so this costs the
/// commits alone, and asking again fetches only the new ones. A commit no
/// branch holds is never fetched: the lookup must not fetch it lazily from
/// the promisor remote, which would serve a fork's.
async fn on_a_branch(url: &str, revision: &str, cache_dir: &Path) -> Result<bool> {
    let probe = std::path::absolute(cache_dir.join("branches").join(cache_key(url, "")))
        .context("cannot resolve the cache directory")?;
    if !probe.join("HEAD").exists() {
        tokio::fs::create_dir_all(&probe)
            .await
            .with_context(|| format!("cannot create the cache directory {}", probe.display()))?;
        git(&probe, &["init", "--quiet", "--bare"]).await?;
        git(&probe, &["remote", "add", "origin", url]).await?;
    }
    git(
        &probe,
        &[
            "fetch",
            "--quiet",
            "--filter=tree:0",
            "--no-tags",
            "--prune",
            "origin",
            "+refs/heads/*:refs/heads/*",
        ],
    )
    .await
    .with_context(|| format!("cannot list the history of the branches of {url}"))?;

    // Fails, rather than printing nothing, when the commit is not there.
    let output = command(
        &probe,
        &[
            "for-each-ref",
            "--count=1",
            "--contains",
            revision,
            "refs/heads",
        ],
    )
    .env("GIT_NO_LAZY_FETCH", "1")
    .output()
    .await
    .context("cannot run `git`; pollen needs it on PATH")?;
    Ok(output.status.success() && !output.stdout.is_empty())
}

/// One cache directory per `(url, revision)`, so two pins never clobber each other.
fn cache_key(url: &str, revision: &str) -> String {
    let digest = Sha256::digest(format!("{url}\n{revision}").as_bytes());
    let slug: String = url
        .trim_end_matches(['/', '\\'])
        .trim_end_matches(".git")
        .rsplit(['/', '\\', ':'])
        .next()
        .unwrap_or("repo")
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '-'
            }
        })
        .collect();
    format!("{slug}-{}", hex::encode(&digest[..8]))
}

/// How the revision was brought into the cache, which decides what
/// `resolve` is allowed to trust.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fetch {
    /// The revision itself was fetched, so `FETCH_HEAD` is exactly it.
    Pinned,
    /// Every branch and tag was fetched; `FETCH_HEAD` means nothing here.
    Full,
    /// Nothing was fetched; the previous run left the revision at `HEAD`.
    Skipped,
}

/// A shallow fetch of the single revision, falling back to a full one.
///
/// `--depth 1 <revision>` is refused by servers that disallow fetching an
/// arbitrary commit, and by older ones for tags, hence the fallback rather
/// than a hard failure.
async fn fetch(repo_dir: &Path, revision: &str) -> Result<Fetch> {
    if git(
        repo_dir,
        &["fetch", "--quiet", "--depth", "1", "origin", revision],
    )
    .await
    .is_ok()
    {
        return Ok(Fetch::Pinned);
    }

    tracing::debug!(%revision, "shallow fetch refused, falling back to a full fetch");
    git(
        repo_dir,
        &[
            "fetch",
            "--quiet",
            "--force",
            "--tags",
            "origin",
            "+refs/heads/*:refs/remotes/origin/*",
        ],
    )
    .await
    .map(|_| Fetch::Full)
}

/// Turn a revision into a commit, without ever guessing.
///
/// A full fetch leaves `FETCH_HEAD` pointing at the remote's branches, so
/// trusting it there would silently resolve a mistyped tag to the default
/// branch. It only names the requested revision after a pinned fetch.
async fn resolve(repo_dir: &Path, revision: &str, fetched: Fetch) -> Result<String> {
    let mut candidates = vec![
        revision.to_owned(),
        format!("refs/tags/{revision}"),
        format!("refs/remotes/origin/{revision}"),
    ];
    match fetched {
        Fetch::Pinned => candidates.push("FETCH_HEAD".to_owned()),
        Fetch::Skipped => candidates.push("HEAD".to_owned()),
        Fetch::Full => {}
    }

    for candidate in &candidates {
        let spec = format!("{candidate}^{{commit}}");
        if let Ok(output) = git(repo_dir, &["rev-parse", "--verify", "--quiet", &spec]).await {
            let commit = output.trim().to_owned();
            if !commit.is_empty() {
                return Ok(commit);
            }
        }
    }

    bail!("no local ref matches `{revision}`")
}

/// Every tag `url` publishes, peeled to its commit, without fetching anything.
///
/// `dir` is where `git` runs, so a relative path to a local repository
/// resolves the way the config meant it.
///
/// # Errors
///
/// When `git` is missing or the remote cannot be reached.
pub async fn remote_tags(url: &str, dir: &Path) -> Result<Vec<RemoteTag>> {
    let output = git(dir, &["ls-remote", "--tags", url])
        .await
        .with_context(|| format!("cannot list the tags of {url}"))?;
    Ok(parse_ls_remote(&output))
}

/// When `tag` was made on `url`: the tagger date of an annotated tag, the
/// committer date of a lightweight one, or `None` when git records neither.
///
/// The tag is fetched one commit deep into a bare repository kept per remote
/// under the cache, so asking again fetches nothing new. `dir` is where `git`
/// runs, as for [`remote_tags`].
///
/// # Errors
///
/// When the fetch fails, or the tag no longer points to `tag.commit`.
pub async fn tag_date(
    url: &str,
    tag: &RemoteTag,
    dir: &Path,
    cache_dir: &Path,
) -> Result<Option<SystemTime>> {
    let tags_dir = std::path::absolute(cache_dir.join("tags").join(cache_key(url, "")))
        .context("cannot resolve the cache directory")?;
    if !tags_dir.join("HEAD").exists() {
        tokio::fs::create_dir_all(&tags_dir)
            .await
            .with_context(|| format!("cannot create the cache directory {}", tags_dir.display()))?;
        git(&tags_dir, &["init", "--quiet", "--bare"]).await?;
    }
    let git_dir = tags_dir
        .to_str()
        .context("the cache directory is not valid UTF-8")?;

    let reference = format!("refs/tags/{}", tag.name);
    git(
        dir,
        &[
            "--git-dir",
            git_dir,
            "fetch",
            "--quiet",
            "--no-tags",
            "--depth",
            "1",
            url,
            &format!("+{reference}:{reference}"),
        ],
    )
    .await
    .with_context(|| format!("cannot fetch `{}` from {url} to read its date", tag.name))?;

    let record = git(
        dir,
        &[
            "--git-dir",
            git_dir,
            "for-each-ref",
            "--format=%(objectname)%09%(*objectname)%09%(creatordate:unix)",
            &reference,
        ],
    )
    .await?;
    let mut fields = record.trim_end_matches(['\r', '\n']).split('\t');
    let (object, peeled, date) = (
        fields.next().unwrap_or_default(),
        fields.next().unwrap_or_default(),
        fields.next().unwrap_or_default(),
    );
    let commit = if peeled.is_empty() { object } else { peeled };
    if !commit.eq_ignore_ascii_case(&tag.commit) {
        bail!(
            "`{}` moved on {url} while pollen read it; run again",
            tag.name
        );
    }
    Ok(date
        .parse()
        .ok()
        .map(|seconds| UNIX_EPOCH + Duration::from_secs(seconds)))
}

/// Whether the remote has a branch named `revision` and no tag of that name.
///
/// Asked of the remote because a pinned fetch leaves no local ref behind to
/// tell the two apart. A failed query is not worth failing the run over.
async fn names_a_branch(repo_dir: &Path, revision: &str) -> bool {
    let refs = match git(
        repo_dir,
        &["ls-remote", "--heads", "--tags", "origin", revision],
    )
    .await
    {
        Ok(refs) => refs,
        Err(error) => {
            tracing::debug!(%revision, "cannot list the remote refs: {error:#}");
            return false;
        }
    };
    let names: Vec<&str> = refs
        .lines()
        .filter_map(|line| line.split('\t').nth(1))
        .collect();
    let branch = format!("refs/heads/{revision}");
    let tag = format!("refs/tags/{revision}");
    names.contains(&branch.as_str())
        && !names.iter().any(|name| name.trim_end_matches("^{}") == tag)
}

fn command(repo_dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    // Git for Windows stops at 260-character paths without this, and a skill
    // nested in the cache easily passes that. Other platforms ignore it.
    command
        .args(["-c", "core.longpaths=true"])
        .args(args)
        .current_dir(repo_dir)
        .stdin(Stdio::null());
    command
}

async fn git(repo_dir: &Path, args: &[&str]) -> Result<String> {
    tracing::trace!(dir = %repo_dir.display(), ?args, "running git");
    let output = command(repo_dir, args)
        .output()
        .await
        .context("cannot run `git`; pollen needs it on PATH")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("git {} failed: {}", args.join(" "), stderr.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_keys_separate_revisions_of_one_repository() {
        let one = cache_key("https://github.com/toto/tata.git", "1.2.3");
        let two = cache_key("https://github.com/toto/tata.git", "1.2.4");

        assert!(one.starts_with("tata-"), "{one}");
        assert_ne!(one, two);
    }

    #[test]
    fn cache_keys_survive_an_ssh_url() {
        let key = cache_key("git@github.com:toto/tata.git", "main");

        assert!(key.starts_with("tata-"), "{key}");
    }

    #[test]
    fn cache_keys_name_a_local_path_after_its_last_directory() {
        for url in [r"C:\repos\tata", "C:/repos/tata/", "/srv/git/tata.git/"] {
            let key = cache_key(url, "main");

            assert!(key.starts_with("tata-"), "{url} gave {key}");
        }
    }

    #[test]
    fn lifts_the_windows_path_length_limit_on_every_call() {
        let command = command(Path::new("."), &["fetch", "origin"]);
        let args: Vec<_> = command.as_std().get_args().collect();

        assert_eq!(args, ["-c", "core.longpaths=true", "fetch", "origin"]);
    }

    fn tags(pairs: &[(&str, &str)]) -> Vec<RemoteTag> {
        pairs
            .iter()
            .map(|(name, commit)| RemoteTag {
                name: (*name).to_owned(),
                commit: (*commit).to_owned(),
            })
            .collect()
    }

    const RELEASED: &str = "1111111111111111111111111111111111111111";
    const IMPOSTOR: &str = "2222222222222222222222222222222222222222";

    #[test]
    fn a_commit_a_tag_points_to_is_a_release() {
        let tags = tags(&[
            ("v0.4.0", "0000000000000000000000000000000000000000"),
            ("v0.4.1", RELEASED),
        ]);

        assert!(verify_release("u", RELEASED, None, &tags).unwrap());
        assert!(verify_release("u", &RELEASED.to_uppercase(), None, &tags).unwrap());
        assert!(verify_release("u", RELEASED, Some("v0.4.1"), &tags).unwrap());
        assert!(verify_release("u", RELEASED, Some("0.4.1"), &tags).unwrap());
        assert!(!verify_release("u", IMPOSTOR, None, &tags).unwrap());
    }

    #[test]
    fn refuses_a_comment_naming_another_release() {
        let tags = tags(&[("v0.4.0", IMPOSTOR), ("v0.4.1", RELEASED)]);

        let impostor = verify_release("u", IMPOSTOR, Some("v0.4.1"), &tags)
            .unwrap_err()
            .to_string();
        let missing = verify_release("u", IMPOSTOR, Some("v0.4.1"), &tags[..1])
            .unwrap_err()
            .to_string();

        assert!(
            impostor.contains(&format!("`v0.4.1` is commit {RELEASED}")),
            "{impostor}"
        );
        assert!(missing.contains("has no such tag"), "{missing}");
    }

    #[test]
    fn refuses_an_unpublished_commit_unless_allowed() {
        let error = unpublished("u", IMPOSTOR, false).unwrap_err().to_string();

        assert!(error.contains("no tag or branch holds"), "{error}");
        assert!(error.contains("--allow-unpublished-revision"), "{error}");
        unpublished("u", IMPOSTOR, true).unwrap();
    }

    /// `origin` with a commit on `main` no tag points to, and one whose branch
    /// was deleted but that the remote still serves, as GitHub serves a
    /// fork's commit through the URL of the repository forked.
    fn untagged_and_impostor(origin: &Path) -> (String, String) {
        for args in [
            vec!["config", "uploadpack.allowAnySHA1InWant", "true"],
            vec!["commit", "--quiet", "--allow-empty", "--message", "on main"],
        ] {
            run_git(origin, &args);
        }
        let untagged = run_git(origin, &["rev-parse", "HEAD"]);
        for args in [
            vec!["switch", "--quiet", "--create", "fork"],
            vec!["commit", "--quiet", "--allow-empty", "--message", "fork"],
        ] {
            run_git(origin, &args);
        }
        let impostor = run_git(origin, &["rev-parse", "HEAD"]);
        for args in [
            vec!["switch", "--quiet", "main"],
            vec!["branch", "--quiet", "--delete", "--force", "fork"],
        ] {
            run_git(origin, &args);
        }
        (untagged, impostor)
    }

    #[tokio::test]
    async fn checks_out_a_pinned_commit_only_when_the_origin_published_it() {
        let origin = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        seed_repository(origin.path());
        let url = origin.path().to_str().unwrap();
        let tagged = run_git(origin.path(), &["rev-parse", "v1.0.0"]);
        let (untagged, impostor) = untagged_and_impostor(origin.path());

        checkout(url, &tagged, Some("v1.0.0"), cache.path(), false, false)
            .await
            .unwrap();
        checkout(url, &untagged, None, cache.path(), false, false)
            .await
            .unwrap();
        let error = checkout(url, &impostor, None, cache.path(), false, false)
            .await
            .unwrap_err()
            .to_string();
        let allowed = checkout(url, &impostor, None, cache.path(), false, true)
            .await
            .unwrap();
        let offline = checkout(url, &impostor, None, cache.path(), true, false)
            .await
            .unwrap();

        assert!(error.contains("no tag or branch holds"), "{error}");
        let probe = cache.path().join("branches").join(cache_key(url, ""));
        let fetched = std::process::Command::new("git")
            .args(["cat-file", "-e", &impostor])
            .current_dir(&probe)
            .env("GIT_NO_LAZY_FETCH", "1")
            .status()
            .unwrap();
        assert!(
            !fetched.success(),
            "looking the commit up must not fetch it"
        );
        assert_eq!(allowed.resolved.as_deref(), Some(impostor.as_str()));
        assert_eq!(
            offline.resolved.as_deref(),
            Some(impostor.as_str()),
            "offline, nothing is asked of the remote"
        );
    }

    #[tokio::test]
    async fn checks_a_tag_out_of_a_local_repository() {
        let origin = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        seed_repository(origin.path());

        let materialized = checkout(
            origin.path().to_str().unwrap(),
            "v1.0.0",
            None,
            cache.path(),
            false,
            false,
        )
        .await
        .unwrap();

        assert!(materialized.root.join("skills/demo/SKILL.md").is_file());
        assert_eq!(materialized.resolved.as_ref().unwrap().len(), 40);
    }

    #[tokio::test]
    async fn refuses_an_unknown_revision() {
        let origin = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        seed_repository(origin.path());

        let error = checkout(
            origin.path().to_str().unwrap(),
            "v9.9.9",
            None,
            cache.path(),
            false,
            false,
        )
        .await
        .unwrap_err()
        .to_string();

        assert!(error.contains("v9.9.9"), "{error}");
    }

    #[tokio::test]
    async fn serves_a_cached_revision_offline() {
        let origin = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        seed_repository(origin.path());
        let url = origin.path().to_str().unwrap();

        checkout(url, "v1.0.0", None, cache.path(), false, false)
            .await
            .unwrap();
        let offline = checkout(url, "v1.0.0", None, cache.path(), true, false)
            .await
            .unwrap();

        assert!(offline.root.join("skills/demo/SKILL.md").is_file());
    }

    #[tokio::test]
    async fn lists_the_remote_tags_with_their_commits() {
        let origin = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        seed_repository(origin.path());
        let url = origin.path().to_str().unwrap();
        let checked_out = checkout(url, "v1.0.0", None, cache.path(), false, false)
            .await
            .unwrap();

        let tags = remote_tags(url, cache.path()).await.unwrap();

        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].name, "v1.0.0");
        assert_eq!(Some(&tags[0].commit), checked_out.resolved.as_ref());
    }

    #[tokio::test]
    async fn tells_a_branch_from_a_tag() {
        let origin = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        seed_repository(origin.path());
        let url = origin.path().to_str().unwrap();

        let branch = checkout(url, "main", None, cache.path(), false, false)
            .await
            .unwrap();
        let tag = checkout(url, "v1.0.0", None, cache.path(), false, false)
            .await
            .unwrap();

        assert!(names_a_branch(&branch.root, "main").await);
        assert!(!names_a_branch(&tag.root, "v1.0.0").await);
        assert!(!names_a_branch(&tag.root, "nothing").await);
    }

    #[tokio::test]
    async fn dates_a_tag_by_its_tagger_or_its_commit_whatever_the_time_zone() {
        let origin = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let root = origin.path();
        dated(root, "1700000000 +1400", &["init", "--quiet"]);
        dated(
            root,
            "1700000000 +1400",
            &["commit", "--quiet", "--allow-empty", "--message", "seed"],
        );
        dated(root, "1700000000 +1400", &["tag", "v1.0.0"]);
        dated(
            root,
            "1710000000 -1200",
            &["tag", "--annotate", "--message", "v1.1.0", "v1.1.0"],
        );
        let url = root.to_str().unwrap();

        let mut dates = Vec::new();
        for tag in remote_tags(url, cache.path()).await.unwrap() {
            dates.push(
                tag_date(url, &tag, cache.path(), cache.path())
                    .await
                    .unwrap(),
            );
        }

        assert_eq!(
            dates,
            [
                Some(UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
                Some(UNIX_EPOCH + Duration::from_secs(1_710_000_000)),
            ]
        );
    }

    #[tokio::test]
    async fn a_tag_without_a_tagger_has_no_date() {
        let origin = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let root = origin.path();
        dated(root, DATE, &["init", "--quiet"]);
        dated(
            root,
            DATE,
            &["commit", "--quiet", "--allow-empty", "--message", "seed"],
        );
        let commit = dated(root, DATE, &["rev-parse", "HEAD"]);
        std::fs::write(
            root.join("tag"),
            format!("object {commit}\ntype commit\ntag v1.0.0\n\nNo tagger line.\n"),
        )
        .unwrap();
        let object = dated(
            root,
            DATE,
            &["hash-object", "-t", "tag", "-w", "--literally", "tag"],
        );
        dated(root, DATE, &["update-ref", "refs/tags/v1.0.0", &object]);
        let url = root.to_str().unwrap();
        let tags = remote_tags(url, cache.path()).await.unwrap();

        let date = tag_date(url, &tags[0], cache.path(), cache.path()).await;

        assert_eq!(date.unwrap(), None);
    }

    #[tokio::test]
    async fn refuses_a_tag_that_moved_since_it_was_listed() {
        let origin = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        seed_repository(origin.path());
        let url = origin.path().to_str().unwrap();
        let mut tag = remote_tags(url, cache.path()).await.unwrap().remove(0);
        tag.commit = "0".repeat(40);

        let error = tag_date(url, &tag, cache.path(), cache.path())
            .await
            .unwrap_err()
            .to_string();

        assert!(error.contains("moved"), "{error}");
    }

    const DATE: &str = "1700000000 +0000";

    /// Run `git` in `root` with `date` as the author, committer and tagger
    /// date, and return what it printed.
    fn dated(root: &Path, date: &str, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(args)
            .current_dir(root)
            .env("GIT_AUTHOR_NAME", "pollen tests")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "pollen tests")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn seed_repository(root: &Path) {
        let skill = root.join("skills/demo");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(
            skill.join("SKILL.md"),
            "---\nname: demo\ndescription: A demo skill.\n---\n",
        )
        .unwrap();

        for args in [
            vec!["init", "--quiet", "--initial-branch", "main"],
            vec!["config", "user.email", "test@example.invalid"],
            vec!["config", "user.name", "pollen tests"],
            vec!["config", "commit.gpgsign", "false"],
            vec!["config", "tag.gpgsign", "false"],
            vec!["add", "."],
            vec!["commit", "--quiet", "--message", "seed"],
            vec!["tag", "v1.0.0"],
        ] {
            run_git(root, &args);
        }
    }

    fn run_git(root: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }
}
