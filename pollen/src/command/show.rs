use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use pollen_core::agent::{self, Details};
use pollen_core::config::{AgentSelection, Client, Destination, PathSpec};
use pollen_core::source::{relative_slug, repository_name};
use pollen_core::version::{self, RemoteTag};
use pollen_core::{discovery, skill};
use serde::Serialize;

use crate::cli::{Format, Options};
use crate::source::git;

/// Descriptions longer than this are cut in the text listing.
const DESCRIPTION_WIDTH: usize = 90;

/// What one source provides at one revision.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Listing {
    /// The URL or path that was inspected.
    pub repo: String,
    /// The revision that was checked out: the one asked for, the newest
    /// release, or `HEAD` when the source has none.
    pub revision: String,
    /// The release that revision stands for, when it is one.
    pub release: Option<String>,
    /// The commit the revision resolved to.
    pub commit: String,
    /// Every skill directory found, ordered by path.
    pub skills: Vec<Entry>,
    /// Every agent file found under the directories asked for, in the order
    /// they were asked for, then by path.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<AgentEntry>,
}

/// A directory of agent files to list, and the client whose rules they are
/// checked against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentDirectory {
    pub path: PathBuf,
    pub client: Client,
}

/// One agent file found in the source.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AgentEntry {
    /// Its path inside the source.
    pub path: String,
    /// The client whose rules it was checked against.
    pub client: Client,
    /// The name of a valid agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The `description` of a valid agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// What a valid agent's frontmatter grants.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Details>,
    /// Why the agent is invalid for its client.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// One skill directory found in the source.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Entry {
    /// Its path inside the source, the form `paths:` takes.
    pub path: String,
    /// The `name` of a valid skill.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The `description` of a valid skill.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// What a valid skill's frontmatter grants: the hooks it declares, when
    /// it declares any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Details>,
    /// Why the skill breaks the Agent Skills specification.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// # Errors
///
/// When the source cannot be fetched, the revision names nothing, or `path`
/// is missing from the source.
pub async fn run(
    options: &Options,
    repo: &str,
    revision: Option<&str>,
    path: Option<&Path>,
    agents: &[AgentDirectory],
    format: Format,
) -> Result<()> {
    let listing = inspect(
        repo,
        revision,
        path,
        agents,
        &options.cache_dir(),
        options.offline,
    )
    .await?;
    match format {
        Format::Text => print!("{}", render(&listing)),
        Format::Json => println!("{}", serde_json::to_string_pretty(&listing)?),
    }
    Ok(())
}

/// Check `repo` out at `revision` — its newest release when `None` — and list
/// the skills under `path`, the whole source when `None`, and the agent
/// files directly under each directory of `agents`, for its client.
///
/// A skill or an agent that is invalid is listed with its error rather than
/// failing the run: `show` is how a catalog in progress gets inspected too.
///
/// # Errors
///
/// When the source cannot be fetched, the revision names nothing, or `path`
/// or a directory of `agents` is missing from the source.
pub async fn inspect(
    repo: &str,
    revision: Option<&str>,
    path: Option<&Path>,
    agents: &[AgentDirectory],
    cache_dir: &Path,
    offline: bool,
) -> Result<Listing> {
    // Run `git ls-remote` from the working directory, so a relative path to a
    // local repository resolves the way it was typed.
    let tags = if offline {
        Vec::new()
    } else {
        git::remote_tags(repo, Path::new(".")).await?
    };
    let (revision, release) = pick_revision(revision, &tags, offline)?;

    // Showing a commit is how one reviews it, so one its repository did not
    // publish is shown with a warning rather than refused.
    let checkout = git::checkout(repo, &revision, None, cache_dir, offline, true).await?;
    let root = checkout.root.canonicalize()?;
    let spec = PathSpec {
        path: path.map_or_else(|| PathBuf::from("."), Path::to_path_buf),
        recurse: true,
        exclude: None,
    };

    let skills = discovery::discover(&root, &spec)?
        .into_iter()
        .map(|dir| {
            // The root of the source is `.`, the path `skills:` takes for it.
            let path = Some(relative_slug(&root, &dir))
                .filter(|path| !path.is_empty())
                .unwrap_or_else(|| ".".to_owned());
            let loaded = match repository_name(repo).filter(|_| dir == root) {
                Some(repository) => skill::load_repository_root(&dir, repository, false),
                None => skill::load(&dir, false),
            };
            match loaded {
                Ok(frontmatter) => Entry {
                    path,
                    details: Details::of_hooks(frontmatter.hooks()),
                    name: Some(frontmatter.name),
                    description: Some(frontmatter.description),
                    error: None,
                },
                Err(error) => Entry {
                    path,
                    name: None,
                    description: None,
                    details: None,
                    error: Some(error.to_string()),
                },
            }
        })
        .collect();

    let mut listed = Vec::new();
    for directory in agents {
        let selection = AgentSelection {
            path: directory.path.clone(),
            exclude: None,
            destination: Destination::Clients(vec![directory.client]),
        };
        for file in discovery::agent_files(&root, &selection)? {
            let path = relative_slug(&root, &file);
            let checked = agent::load(&file, false)
                .and_then(|found| found.check(directory.client).map(|()| found));
            listed.push(match checked {
                Ok(found) => AgentEntry {
                    path,
                    client: directory.client,
                    name: Some(found.name),
                    description: found.description,
                    details: Some(found.details),
                    error: None,
                },
                Err(error) => AgentEntry {
                    path,
                    client: directory.client,
                    name: None,
                    description: None,
                    details: None,
                    error: Some(error.problem),
                },
            });
        }
    }

    Ok(Listing {
        repo: repo.to_owned(),
        revision,
        release,
        commit: checkout.resolved.unwrap_or_default(),
        skills,
        agents: listed,
    })
}

/// The revision to check out, and the release it stands for.
fn pick_revision(
    asked: Option<&str>,
    tags: &[RemoteTag],
    offline: bool,
) -> Result<(String, Option<String>)> {
    if let Some(revision) = asked {
        let release = version::current(revision, tags).map(|tag| tag.name.clone());
        return Ok((revision.to_owned(), release));
    }
    if offline {
        bail!("--offline cannot look up the newest release; pass --revision");
    }
    Ok(version::latest(tags).map_or_else(
        || ("HEAD".to_owned(), None),
        |tag| (tag.name.clone(), Some(tag.name.clone())),
    ))
}

/// What a skill's or an agent's frontmatter grants, under its line: the
/// summary, then each hook it declares.
fn write_details(out: &mut String, width: usize, details: Option<&Details>) {
    let Some(details) = details.filter(|details| !details.is_empty()) else {
        return;
    };
    let _ = writeln!(out, "  {:width$}  {details}", "");
    for hook in &details.hooks {
        let _ = writeln!(out, "  {:width$}  hook {hook}", "");
    }
}

/// The text listing: a header, one line per skill, one per agent followed by
/// what its frontmatter grants, and the line to pin it.
#[must_use]
pub fn render(listing: &Listing) -> String {
    let short = listing.commit.get(..8).unwrap_or(&listing.commit);
    let mut out = String::new();
    let _ = writeln!(out, "{} @ {} ({short})", listing.repo, listing.revision);

    let width = listing
        .skills
        .iter()
        .map(|entry| entry.path.chars().count())
        .chain(
            listing
                .agents
                .iter()
                .map(|entry| entry.path.chars().count()),
        )
        .max()
        .unwrap_or(0);
    for entry in &listing.skills {
        let detail = match (&entry.description, &entry.error) {
            (Some(description), _) => truncate(description, DESCRIPTION_WIDTH),
            (None, Some(error)) => format!("invalid: {error}"),
            (None, None) => String::new(),
        };
        let _ = writeln!(out, "  {:width$}  {detail}", entry.path);
        write_details(&mut out, width, entry.details.as_ref());
    }
    for entry in &listing.agents {
        let client = entry.client;
        let detail = match (&entry.description, &entry.error) {
            (_, Some(error)) => format!("invalid agent: {error}"),
            (Some(description), None) => {
                format!(
                    "{client} agent: {}",
                    truncate(description, DESCRIPTION_WIDTH)
                )
            }
            (None, None) => format!("{client} agent"),
        };
        let _ = writeln!(out, "  {:width$}  {detail}", entry.path);
        write_details(&mut out, width, entry.details.as_ref());
    }

    let invalid = listing
        .skills
        .iter()
        .filter(|entry| entry.error.is_some())
        .count();
    let valid = listing.skills.len() - invalid;
    let _ = write!(out, "{valid} skill(s)");
    if invalid > 0 {
        let _ = write!(out, ", {invalid} invalid");
    }
    if !listing.agents.is_empty() {
        let invalid = listing
            .agents
            .iter()
            .filter(|entry| entry.error.is_some())
            .count();
        let _ = write!(out, "; {} agent(s)", listing.agents.len() - invalid);
        if invalid > 0 {
            let _ = write!(out, ", {invalid} invalid");
        }
    }
    let _ = writeln!(out);

    if !listing.commit.is_empty() {
        let comment = listing
            .release
            .as_ref()
            .map_or_else(String::new, |release| format!("  # {release}"));
        let _ = writeln!(out, "pin with: revision: {}{comment}", listing.commit);
    }
    out
}

/// `text` cut to `width` characters, with an ellipsis when something was cut.
fn truncate(text: &str, width: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= width {
        return text;
    }
    let cut: String = text.chars().take(width - 1).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    use pollen_core::hook::Hook;
    use std::process::Command;

    fn git_command(root: &Path, args: &[&str]) -> Command {
        let mut command = Command::new("git");
        command
            .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(args)
            .current_dir(root)
            .env("GIT_AUTHOR_NAME", "test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid");
        command
    }

    fn git(root: &Path, args: &[&str]) {
        let status = git_command(root, args).status().unwrap();
        assert!(status.success(), "git {args:?} failed");
    }

    #[test]
    fn fixtures_commit_and_tag_under_a_global_signing_setup() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join("gitconfig");
        std::fs::write(
            &config,
            "[commit]\n\tgpgsign = true\n[tag]\n\tgpgsign = true\n[gpg]\n\tprogram = false\n",
        )
        .unwrap();
        let repo = tempfile::tempdir().unwrap();
        git(repo.path(), &["init", "--quiet", "-b", "main"]);
        write(repo.path(), "README", "x");
        git(repo.path(), &["add", "-A"]);

        for args in [
            &["commit", "--quiet", "-m", "signed?"][..],
            &["tag", "v1.0.0"],
        ] {
            let status = git_command(repo.path(), args)
                .env("GIT_CONFIG_GLOBAL", &config)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?} tried to sign");
        }
    }

    fn write(root: &Path, relative: &str, text: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn skill(root: &Path, dir: &str, description: &str) {
        let name = dir.rsplit('/').next().unwrap();
        write(
            root,
            &format!("{dir}/SKILL.md"),
            &format!("---\nname: {name}\ndescription: {description}\n---\n\nBody.\n"),
        );
    }

    fn commit(root: &Path, message: &str) {
        git(root, &["add", "-A"]);
        git(root, &["commit", "--quiet", "-m", message]);
    }

    /// A catalog with two releases: v1.0.0 has one skill, v1.1.0 adds a
    /// second one and a broken one.
    fn catalog() -> tempfile::TempDir {
        let origin = tempfile::tempdir().unwrap();
        git(origin.path(), &["init", "--quiet", "-b", "main"]);
        skill(
            origin.path(),
            "skills/docker/dockerfile",
            "Write Dockerfiles.",
        );
        commit(origin.path(), "first");
        git(origin.path(), &["tag", "v1.0.0"]);
        skill(origin.path(), "skills/git/commit-style", "Write commits.");
        write(
            origin.path(),
            "skills/git/broken/SKILL.md",
            "---\nname: Not-Valid\ndescription: x\n---\n",
        );
        commit(origin.path(), "second");
        git(origin.path(), &["tag", "v1.1.0"]);
        origin
    }

    #[tokio::test]
    async fn names_a_skill_at_the_root_of_the_repository_after_the_repository() {
        let parent = tempfile::tempdir().unwrap();
        let origin = parent.path().join("ub-mode");
        std::fs::create_dir(&origin).unwrap();
        git(&origin, &["init", "--quiet", "-b", "main"]);
        write(
            &origin,
            "SKILL.md",
            "---\nname: ub-mode\ndescription: Make it work, then right.\n---\n",
        );
        commit(&origin, "first");
        let cache = tempfile::tempdir().unwrap();

        let listing = inspect(
            &origin.display().to_string(),
            Some("main"),
            None,
            &[],
            cache.path(),
            false,
        )
        .await
        .unwrap();
        assert_eq!(listing.skills.len(), 1);
        assert_eq!(listing.skills[0].path, ".");
        assert_eq!(listing.skills[0].name.as_deref(), Some("ub-mode"));
        assert_eq!(listing.skills[0].error, None);
    }

    fn url(origin: &tempfile::TempDir) -> String {
        origin.path().display().to_string()
    }

    fn paths(listing: &Listing) -> Vec<&str> {
        listing
            .skills
            .iter()
            .map(|entry| entry.path.as_str())
            .collect()
    }

    #[tokio::test]
    async fn lists_the_newest_release_by_default_with_invalid_skills_flagged() {
        let origin = catalog();
        let cache = tempfile::tempdir().unwrap();

        let listing = inspect(&url(&origin), None, None, &[], cache.path(), false)
            .await
            .unwrap();

        assert_eq!(listing.revision, "v1.1.0");
        assert_eq!(listing.release.as_deref(), Some("v1.1.0"));
        assert_eq!(listing.commit.len(), 40);
        assert_eq!(
            paths(&listing),
            [
                "skills/docker/dockerfile",
                "skills/git/broken",
                "skills/git/commit-style"
            ]
        );
        let broken = &listing.skills[1];
        assert!(broken.name.is_none());
        assert!(broken.error.is_some());
        assert_eq!(
            listing.skills[2].description.as_deref(),
            Some("Write commits.")
        );
    }

    #[tokio::test]
    async fn shows_the_revision_asked_for_and_the_release_it_stands_for() {
        let origin = catalog();
        let cache = tempfile::tempdir().unwrap();

        let listing = inspect(
            &url(&origin),
            Some("v1.0.0"),
            None,
            &[],
            cache.path(),
            false,
        )
        .await
        .unwrap();

        assert_eq!(listing.revision, "v1.0.0");
        assert_eq!(listing.release.as_deref(), Some("v1.0.0"));
        assert_eq!(paths(&listing), ["skills/docker/dockerfile"]);
    }

    #[tokio::test]
    async fn restricts_the_listing_to_a_path() {
        let origin = catalog();
        let cache = tempfile::tempdir().unwrap();

        let listing = inspect(
            &url(&origin),
            None,
            Some(Path::new("skills/docker")),
            &[],
            cache.path(),
            false,
        )
        .await
        .unwrap();

        assert_eq!(paths(&listing), ["skills/docker/dockerfile"]);
    }

    #[tokio::test]
    async fn falls_back_to_head_when_the_source_has_no_release() {
        let origin = tempfile::tempdir().unwrap();
        git(origin.path(), &["init", "--quiet", "-b", "main"]);
        skill(origin.path(), "skills/only", "The only skill.");
        commit(origin.path(), "first");
        let cache = tempfile::tempdir().unwrap();

        let listing = inspect(&url(&origin), None, None, &[], cache.path(), false)
            .await
            .unwrap();

        assert_eq!(listing.revision, "HEAD");
        assert_eq!(listing.release, None);
        assert_eq!(paths(&listing), ["skills/only"]);
    }

    #[tokio::test]
    async fn offline_needs_an_explicit_revision() {
        let cache = tempfile::tempdir().unwrap();

        let result = inspect(
            "https://example.invalid/x",
            None,
            None,
            &[],
            cache.path(),
            true,
        )
        .await;

        assert!(result.is_err());
    }

    fn listing(skills: Vec<Entry>) -> Listing {
        Listing {
            repo: "https://example.invalid/skills".to_owned(),
            revision: "v1.1.0".to_owned(),
            release: Some("v1.1.0".to_owned()),
            commit: "5984faabb700c59271614f35fe5f2e29939ef89f".to_owned(),
            skills,
            agents: Vec::new(),
        }
    }

    fn valid(path: &str, description: &str) -> Entry {
        Entry {
            path: path.to_owned(),
            name: Some(path.rsplit('/').next().unwrap().to_owned()),
            description: Some(description.to_owned()),
            details: None,
            error: None,
        }
    }

    #[test]
    fn renders_one_aligned_line_per_skill_and_the_pin() {
        let text = render(&listing(vec![
            valid("skills/a", "First."),
            valid("skills/longer-name", "Second."),
            Entry {
                path: "skills/bad".to_owned(),
                name: None,
                description: None,
                details: None,
                error: Some("no SKILL.md".to_owned()),
            },
        ]));

        assert_eq!(
            text,
            "https://example.invalid/skills @ v1.1.0 (5984faab)\n\
             \x20 skills/a            First.\n\
             \x20 skills/longer-name  Second.\n\
             \x20 skills/bad          invalid: no SKILL.md\n\
             2 skill(s), 1 invalid\n\
             pin with: revision: 5984faabb700c59271614f35fe5f2e29939ef89f  # v1.1.0\n"
        );
    }

    #[tokio::test]
    async fn lists_the_agents_of_each_directory_asked_for() {
        let origin = catalog();
        write(
            origin.path(),
            "agents/claude/reviewer.md",
            "---\nname: reviewer\ndescription: Reviews code.\ntools: Read\n---\n",
        );
        write(origin.path(), "agents/claude/README.md", "# Agents\n");
        write(
            origin.path(),
            "agents/opencode/docs.md",
            "---\ndescription: Writes docs.\n---\n",
        );
        commit(origin.path(), "agents");
        let cache = tempfile::tempdir().unwrap();
        let specs = [
            AgentDirectory {
                path: PathBuf::from("agents/claude"),
                client: Client::ClaudeCode,
            },
            AgentDirectory {
                path: PathBuf::from("agents/opencode"),
                client: Client::OpenCode,
            },
        ];

        let listing = inspect(
            &url(&origin),
            Some("main"),
            None,
            &specs,
            cache.path(),
            false,
        )
        .await
        .unwrap();

        let agents: Vec<_> = listing
            .agents
            .iter()
            .map(|entry| (entry.path.as_str(), entry.client, entry.name.as_deref()))
            .collect();
        assert_eq!(
            agents,
            [
                ("agents/claude/README.md", Client::ClaudeCode, None),
                (
                    "agents/claude/reviewer.md",
                    Client::ClaudeCode,
                    Some("reviewer")
                ),
                ("agents/opencode/docs.md", Client::OpenCode, Some("docs")),
            ]
        );
        assert!(
            listing.agents[0]
                .error
                .as_deref()
                .unwrap()
                .contains("not a valid agent name")
        );
        assert_eq!(
            listing.agents[1].details.as_ref().unwrap().tools.as_deref(),
            Some("Read")
        );
    }

    #[tokio::test]
    async fn refuses_an_agent_directory_missing_from_the_source() {
        let origin = catalog();
        let cache = tempfile::tempdir().unwrap();
        let spec = AgentDirectory {
            path: PathBuf::from("agents"),
            client: Client::OpenCode,
        };

        let result = inspect(&url(&origin), None, None, &[spec], cache.path(), false).await;

        assert!(result.is_err());
    }

    #[test]
    fn renders_each_agent_with_what_it_grants() {
        let mut listing = listing(vec![valid("skills/a", "First.")]);
        listing.agents = vec![
            AgentEntry {
                path: "agents/reviewer.md".to_owned(),
                client: Client::ClaudeCode,
                name: Some("reviewer".to_owned()),
                description: Some("Reviews code.".to_owned()),
                details: Some(Details {
                    tools: Some("Read, Grep".to_owned()),
                    model: Some("opus".to_owned()),
                    permission: Some("plan".to_owned()),
                    hooks: vec![Hook {
                        event: "PreToolUse".to_owned(),
                        matcher: Some("Bash".to_owned()),
                        command: "./guard.sh".to_owned(),
                    }],
                    mcp_servers: false,
                }),
                error: None,
            },
            AgentEntry {
                path: "agents/README.md".to_owned(),
                client: Client::ClaudeCode,
                name: None,
                description: None,
                details: None,
                error: Some("has no YAML frontmatter".to_owned()),
            },
        ];

        assert_eq!(
            render(&listing),
            "https://example.invalid/skills @ v1.1.0 (5984faab)\n\
             \x20 skills/a            First.\n\
             \x20 agents/reviewer.md  claude-code agent: Reviews code.\n\
             \x20                     tools: Read, Grep; model: opus; permission: plan; hooks: 1\n\
             \x20                     hook PreToolUse Bash: ./guard.sh\n\
             \x20 agents/README.md    invalid agent: has no YAML frontmatter\n\
             1 skill(s); 1 agent(s), 1 invalid\n\
             pin with: revision: 5984faabb700c59271614f35fe5f2e29939ef89f  # v1.1.0\n"
        );
        let json = serde_json::to_value(&listing).unwrap();
        assert_eq!(json["agents"][0]["client"], "claude-code");
        assert_eq!(
            json["agents"][0]["details"]["hooks"][0]["command"],
            "./guard.sh"
        );
    }

    #[test]
    fn cuts_long_descriptions_on_one_line() {
        let long = format!("{}\n  continued", "word ".repeat(40));

        let cut = truncate(&long, DESCRIPTION_WIDTH);

        assert_eq!(cut.chars().count(), DESCRIPTION_WIDTH);
        assert!(cut.ends_with('…'));
        assert!(!cut.contains('\n'));
    }

    #[test]
    fn serializes_only_the_fields_an_entry_has() {
        let json = serde_json::to_value(listing(vec![valid("skills/a", "First.")])).unwrap();

        assert_eq!(
            json["skills"][0],
            serde_json::json!({"path": "skills/a", "name": "a", "description": "First."})
        );
    }
}
