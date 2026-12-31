//! What makes a `well-known` source trustworthy: reading its Agent Skills
//! discovery index (<https://github.com/cloudflare/agent-skills-discovery-rfc>,
//! v0.2.0), selecting from it, and verifying and unpacking the artifacts it
//! lists. The host downloads them.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use crate::archive::{self, Format};
use crate::config::{IndexSelection, is_digest};
use crate::skill::{self, SKILL_FILE};

/// Where an origin serves its index.
pub const INDEX_PATH: &str = "/.well-known/agent-skills/index.json";

/// The one index version pollen reads.
pub const SCHEMA: &str = "https://schemas.agentskills.io/discovery/0.2.0/schema.json";

/// The most bytes an index may weigh. The host stops the download there, since
/// [`Index::parse`] only sees a body already in memory.
pub const MAX_INDEX_BYTES: u64 = 8 * 1024 * 1024;
/// The most bytes an artifact may weigh. The host stops the download there,
/// since [`Entry::unpack`] only sees bytes already in memory.
pub const MAX_ARTIFACT_BYTES: u64 = 64 * 1024 * 1024;

/// The distribution type of a single `SKILL.md`.
pub const SKILL_MD: &str = "skill-md";
/// The distribution type of an archive holding the whole skill directory.
pub const ARCHIVE: &str = "archive";

/// One skill an index lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    /// `skill-md` or `archive`; other values are skipped.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub description: String,
    /// Where the artifact is, relative to the index URL.
    pub url: String,
    /// `sha256:` and the hex SHA-256 of the artifact.
    pub digest: String,
}

/// A parsed index, and the URL its relative links resolve against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    /// The URL the index was read from, after redirects.
    pub url: Url,
    /// The skills it lists, in its order.
    pub skills: Vec<Entry>,
}

/// An artifact as the host downloaded it, not verified yet.
#[derive(Debug, Clone, Copy)]
pub struct Artifact<'a> {
    pub bytes: &'a [u8],
    /// The `Content-Type` header, without its parameters.
    pub content_type: Option<&'a str>,
    /// The URL the bytes came from, after redirects.
    pub url: &'a Url,
}

#[derive(Deserialize)]
struct RawIndex {
    #[serde(rename = "$schema")]
    schema: Option<String>,
    skills: Vec<Entry>,
}

impl Index {
    /// Read an index served at `url`.
    ///
    /// # Errors
    ///
    /// When the body is over [`MAX_INDEX_BYTES`] or not an index, its `$schema`
    /// is missing or not the one pollen reads, or it lists a name twice.
    pub fn parse(body: &str, url: Url) -> Result<Self> {
        check_size(body.as_bytes(), MAX_INDEX_BYTES, &url)?;
        let raw: RawIndex = serde_json::from_str(body)
            .with_context(|| format!("{url} is not an Agent Skills discovery index"))?;
        match raw.schema.as_deref() {
            Some(SCHEMA) => {}
            None => bail!(
                "{url} has no `$schema`, so it is a v0.1.0 index, which pollen does not read; it reads {SCHEMA}"
            ),
            Some(other) => {
                bail!(
                    "{url} uses the index schema {other}, which pollen does not read; it reads {SCHEMA}"
                )
            }
        }
        let mut seen = BTreeSet::new();
        if let Some(duplicate) = raw.skills.iter().find(|entry| !seen.insert(&entry.name)) {
            bail!("{url} lists the skill `{}` twice", duplicate.name);
        }
        Ok(Self {
            url,
            skills: raw.skills,
        })
    }

    /// The entry named `name`, `None` when the index does not list it.
    ///
    /// # Errors
    ///
    /// When the index lists it but pollen cannot install it: see
    /// [`Entry::check`].
    pub fn find(&self, name: &str) -> Result<Option<&Entry>> {
        let Some(entry) = self.skills.iter().find(|entry| entry.name == name) else {
            return Ok(None);
        };
        entry
            .check()
            .map_err(|error| anyhow::anyhow!("{}: {error}", self.url))?;
        Ok(Some(entry))
    }

    /// The entries `selection` takes: the ones its `skills` list names, each
    /// matching its pinned `digest`, else every entry that `exclude` does not
    /// reject and that pollen can install; the others are skipped with a
    /// warning.
    ///
    /// # Errors
    ///
    /// When a listed skill is missing from the index, cannot be installed,
    /// or is published with a digest other than the pinned one.
    pub fn select(&self, selection: &IndexSelection) -> Result<Vec<&Entry>> {
        let url = &self.url;
        let IndexSelection::Only(pins) = selection else {
            let exclude = selection.exclude_regex()?;
            let mut selected = Vec::new();
            for entry in &self.skills {
                if exclude
                    .as_ref()
                    .is_some_and(|pattern| pattern.is_match(&entry.name))
                {
                    tracing::debug!(skill = %entry.name, "excluded");
                } else if let Err(error) = entry.check() {
                    tracing::warn!("{url}: {error}; skipped");
                } else {
                    selected.push(entry);
                }
            }
            return Ok(selected);
        };

        pins.iter()
            .map(|pin| {
                let entry = self
                    .find(&pin.name)?
                    .with_context(|| format!("{url} does not list the skill `{}`", pin.name))?;
                if let Some(digest) = &pin.digest
                    && *digest != entry.digest
                {
                    bail!(
                        "{url}: `{}` is pinned to {digest}, but the index publishes {}. The publisher replaced it, and an index serves only the current version; `pollen outdated` shows the change and `pollen autoupdate` moves the pin",
                        entry.name,
                        entry.digest
                    );
                }
                Ok(entry)
            })
            .collect()
    }
}

impl Entry {
    /// Whether pollen can install this entry.
    ///
    /// # Errors
    ///
    /// When its type is not one pollen knows, its name breaks the Agent
    /// Skills specification, which pollen also relies on to name its
    /// directory, or its digest is not `sha256:` and 64 lowercase hex digits.
    pub fn check(&self) -> Result<()> {
        if !known(&self.kind) {
            bail!(
                "`{}` has the type `{}`, which pollen does not know",
                self.name,
                self.kind
            );
        }
        skill::validate_name(&self.name).map_err(|error| {
            anyhow::anyhow!("`{}` is not a valid skill name: {error}", self.name)
        })?;
        if !is_digest(&self.digest) {
            bail!(
                "`{}` has the digest `{}`, not `sha256:` and 64 lowercase hex digits",
                self.name,
                self.digest
            );
        }
        Ok(())
    }

    /// Check `artifact` against the digest of this entry, then write the skill
    /// it holds into the empty directory `destination`.
    ///
    /// # Errors
    ///
    /// When pollen cannot install the entry (see [`Entry::check`]), the
    /// artifact is over [`MAX_ARTIFACT_BYTES`] or does not match its digest,
    /// its archive format cannot be told or is unsafe to unpack, or it holds no
    /// `SKILL.md` at its root. After an error, `destination` may hold part of
    /// the archive.
    pub fn unpack(&self, artifact: &Artifact<'_>, destination: &Path) -> Result<()> {
        self.check()?;
        check_size(artifact.bytes, MAX_ARTIFACT_BYTES, artifact.url)?;
        let actual = format!("sha256:{}", hex::encode(Sha256::digest(artifact.bytes)));
        if actual != self.digest {
            bail!(
                "{} does not match its digest: the index says {}, the download is {actual}",
                artifact.url,
                self.digest
            );
        }

        if self.kind == SKILL_MD {
            std::fs::write(destination.join(SKILL_FILE), artifact.bytes)?;
            return Ok(());
        }
        let format = Format::detect(artifact.content_type, artifact.url).with_context(|| {
            format!(
                "cannot tell the format of {}: neither its Content-Type nor its extension names .tar.gz or .zip",
                artifact.url
            )
        })?;
        archive::extract(
            artifact.bytes,
            format,
            destination,
            archive::MAX_UNPACKED_BYTES,
        )?;
        if !destination.join(SKILL_FILE).is_file() {
            bail!(
                "the archive at {} has no SKILL.md at its root",
                artifact.url
            );
        }
        Ok(())
    }
}

fn check_size(bytes: &[u8], limit: u64, url: &Url) -> Result<()> {
    if bytes.len() as u64 > limit {
        bail!("{url} is larger than the {limit}-byte limit");
    }
    Ok(())
}

fn known(kind: &str) -> bool {
    matches!(kind, SKILL_MD | ARCHIVE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SkillPin;
    use std::io::Write;

    fn digest(bytes: &[u8]) -> String {
        format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
    }

    fn skill_md(name: &str) -> Vec<u8> {
        format!("---\nname: {name}\ndescription: {name} things\n---\n").into_bytes()
    }

    fn tar_gz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (path, body) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, path, *body).unwrap();
        }
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&builder.into_inner().unwrap()).unwrap();
        encoder.finish().unwrap()
    }

    fn entry(name: &str, kind: &str, url: &str, digest: &str) -> serde_json::Value {
        serde_json::json!({
            "name": name, "type": kind, "description": "d", "url": url, "digest": digest,
        })
    }

    fn index_body(entries: &[serde_json::Value]) -> String {
        serde_json::json!({"$schema": SCHEMA, "skills": entries}).to_string()
    }

    fn index(entries: &[serde_json::Value]) -> Index {
        Index::parse(
            &index_body(entries),
            Url::parse("https://x.example/.well-known/agent-skills/index.json").unwrap(),
        )
        .unwrap()
    }

    fn selection(
        skills: Option<Vec<(&str, Option<&str>)>>,
        exclude: Option<&str>,
    ) -> IndexSelection {
        match skills {
            Some(skills) => IndexSelection::Only(
                skills
                    .into_iter()
                    .map(|(name, digest)| SkillPin {
                        name: name.to_owned(),
                        digest: digest.map(str::to_owned),
                    })
                    .collect(),
            ),
            None => IndexSelection::All {
                exclude: exclude.map(str::to_owned),
            },
        }
    }

    fn names(entries: &[&Entry]) -> Vec<String> {
        entries.iter().map(|entry| entry.name.clone()).collect()
    }

    const A: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn reads_only_the_schema_it_knows() {
        let url = Url::parse("https://x.example/index.json").unwrap();

        assert!(Index::parse(r#"{"skills": []}"#, url.clone()).is_err());
        assert!(
            Index::parse(
                r#"{"$schema": "https://example.invalid/9", "skills": []}"#,
                url.clone()
            )
            .is_err()
        );
        let index = Index::parse(
            &format!(r#"{{"$schema": "{SCHEMA}", "skills": [], "extra": 1}}"#),
            url,
        )
        .unwrap();
        assert_eq!(index.skills, []);
    }

    #[test]
    fn refuses_an_index_over_the_size_limit() {
        let mut body = index_body(&[]);
        body.push_str(&" ".repeat(usize::try_from(MAX_INDEX_BYTES).unwrap()));

        let error = Index::parse(&body, Url::parse("https://x.example/i").unwrap()).unwrap_err();

        assert!(error.to_string().contains("larger than"), "{error}");
    }

    #[test]
    fn refuses_an_index_listing_a_name_twice() {
        let body = index_body(&[entry("a", SKILL_MD, "a", A), entry("a", SKILL_MD, "b", B)]);

        assert!(Index::parse(&body, Url::parse("https://x.example/i").unwrap()).is_err());
    }

    #[test]
    fn selects_every_known_skill_but_the_excluded_ones() {
        let index = index(&[
            entry("keep", SKILL_MD, "k", A),
            entry("experimental-x", ARCHIVE, "e", A),
            entry("future", "plugin", "f", A),
        ]);

        assert_eq!(
            names(&index.select(&selection(None, None)).unwrap()),
            ["keep", "experimental-x"]
        );
        assert_eq!(
            names(
                &index
                    .select(&selection(None, Some("^experimental-")))
                    .unwrap()
            ),
            ["keep"]
        );
    }

    #[test]
    fn skips_the_entries_it_cannot_install_when_following_the_index() {
        let index = index(&[
            entry("keep", SKILL_MD, "k", A),
            entry("PDF_Summarizer", SKILL_MD, "p", A),
            entry("short-digest", SKILL_MD, "s", "sha256:abc"),
            entry("upper-digest", SKILL_MD, "u", &A.to_uppercase()),
        ]);

        assert_eq!(
            names(&index.select(&selection(None, None)).unwrap()),
            ["keep"]
        );
    }

    #[test]
    fn refuses_a_listed_skill_it_cannot_install() {
        let index = index(&[
            entry("PDF_Summarizer", SKILL_MD, "p", A),
            entry("short-digest", SKILL_MD, "s", "sha256:abc"),
            entry("future", "plugin", "f", A),
        ]);

        for (name, reason) in [
            ("PDF_Summarizer", "not a valid skill name"),
            ("short-digest", "64 lowercase hex digits"),
            ("future", "does not know"),
        ] {
            let error = index
                .select(&selection(Some(vec![(name, None)]), None))
                .unwrap_err()
                .to_string();
            assert!(
                error.starts_with("https://x.example/") && error.contains(reason),
                "{error}"
            );
            assert!(index.find(name).is_err());
        }
        assert_eq!(index.find("missing").unwrap(), None);
    }

    #[test]
    fn selects_the_listed_skills_at_their_pinned_digest() {
        let index = index(&[entry("a", SKILL_MD, "a", A), entry("b", SKILL_MD, "b", B)]);

        let selected = index
            .select(&selection(Some(vec![("b", Some(B)), ("a", None)]), None))
            .unwrap();
        assert_eq!(names(&selected), ["b", "a"]);

        let error = index
            .select(&selection(Some(vec![("a", Some(B))]), None))
            .unwrap_err()
            .to_string();
        assert!(error.contains("pinned to") && error.contains(A), "{error}");

        assert!(
            index
                .select(&selection(Some(vec![("missing", None)]), None))
                .is_err()
        );
    }

    fn unpack(
        kind: &str,
        digest: &str,
        bytes: &[u8],
        url: &str,
    ) -> (Result<()>, tempfile::TempDir) {
        let destination = tempfile::tempdir().unwrap();
        let entry: Entry = serde_json::from_value(entry("demo", kind, "x", digest)).unwrap();
        let artifact = Artifact {
            bytes,
            content_type: None,
            url: &Url::parse(url).unwrap(),
        };
        let result = entry.unpack(&artifact, destination.path());
        (result, destination)
    }

    #[test]
    fn unpacks_an_artifact_matching_its_digest() {
        let markdown = skill_md("demo");
        let archive = tar_gz(&[("SKILL.md", &markdown), ("references/more.md", b"more")]);

        let (single, single_dir) = unpack(
            SKILL_MD,
            &digest(&markdown),
            &markdown,
            "https://x.example/SKILL.md",
        );
        let (bundle, bundle_dir) = unpack(
            ARCHIVE,
            &digest(&archive),
            &archive,
            "https://x.example/demo.tar.gz",
        );

        single.unwrap();
        bundle.unwrap();
        assert_eq!(
            std::fs::read(single_dir.path().join(SKILL_FILE)).unwrap(),
            markdown
        );
        assert_eq!(
            std::fs::read(bundle_dir.path().join("references/more.md")).unwrap(),
            b"more"
        );
    }

    #[test]
    fn writes_nothing_from_an_artifact_over_the_size_limit() {
        let oversized = vec![0; usize::try_from(MAX_ARTIFACT_BYTES).unwrap() + 1];

        let (result, destination) = unpack(
            SKILL_MD,
            &digest(&oversized),
            &oversized,
            "https://x.example/SKILL.md",
        );

        let error = result.unwrap_err().to_string();
        assert!(error.contains("larger than"), "{error}");
        assert_eq!(std::fs::read_dir(destination.path()).unwrap().count(), 0);
    }

    #[test]
    fn writes_nothing_from_an_artifact_that_does_not_match_its_digest() {
        let markdown = skill_md("demo");
        let archive = tar_gz(&[("SKILL.md", &markdown)]);

        for (kind, bytes) in [(SKILL_MD, &markdown), (ARCHIVE, &archive)] {
            let (result, destination) = unpack(kind, A, bytes, "https://x.example/demo.tar.gz");

            let error = result.unwrap_err().to_string();
            assert!(error.contains("does not match its digest"), "{error}");
            assert_eq!(std::fs::read_dir(destination.path()).unwrap().count(), 0);
        }
    }

    #[test]
    fn refuses_an_artifact_it_cannot_read_a_skill_from() {
        let bare = tar_gz(&[("README.md", b"no skill")]);

        for (kind, url, reason) in [
            (ARCHIVE, "https://x.example/demo.tar.gz", "no SKILL.md"),
            (ARCHIVE, "https://x.example/demo", "cannot tell the format"),
            ("plugin", "https://x.example/demo.tar.gz", "does not know"),
        ] {
            let (result, _destination) = unpack(kind, &digest(&bare), &bare, url);

            let error = result.unwrap_err().to_string();
            assert!(error.contains(reason), "{error}");
        }
    }
}
