use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;
use pollen_core::state::{InstalledSkill, Kind, State};

use crate::cli::Options;
use crate::command::Context;

/// The skills or agents pollen manages in one directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deployed {
    pub target: PathBuf,
    /// What the directory holds: what its state file records, else what
    /// the run would deploy into it.
    pub kind: Kind,
    /// Its managed entries, keyed by the name they are deployed under.
    pub entries: BTreeMap<String, InstalledSkill>,
}

/// # Errors
///
/// When the config or a directory's state cannot be read.
pub fn run(options: &Options) -> Result<()> {
    for (index, deployed) in installed(options)?.iter().enumerate() {
        if index > 0 {
            println!();
        }
        match deployed.kind {
            Kind::Skills => println!("{}:", deployed.target.display()),
            Kind::Agents => println!("{} (agents):", deployed.target.display()),
        }

        let width = deployed.entries.keys().map(String::len).max().unwrap_or(0);
        for (name, entry) in &deployed.entries {
            println!("{}", line(name, width, entry));
        }
    }
    Ok(())
}

/// Read what pollen installed in every directory an update with `options`
/// visits: those the config's entries deploy skills or agents into, and the
/// known client directories whose state file names the config.
///
/// # Errors
///
/// When the config or a directory's state cannot be read.
pub fn installed(options: &Options) -> Result<Vec<Deployed>> {
    let context = Context::open(options)?;
    context
        .directories()
        .into_iter()
        .map(|(target, kind)| {
            let state = State::read(&target)?.unwrap_or_else(|| State::new(kind));
            tracing::debug!(target = %target.display(), count = state.entries.len(), "installed");
            Ok(Deployed {
                target,
                kind: state.kind,
                entries: state.entries,
            })
        })
        .collect()
}

/// One entry of the listing; a skill at the root of its source has no path,
/// so the line ends with its origin.
fn line(name: &str, width: usize, entry: &InstalledSkill) -> String {
    let line = format!("  {name:width$}  {}  {}", origin(entry), entry.source_path);
    line.trim_end().to_owned()
}

fn origin(entry: &InstalledSkill) -> String {
    match (&entry.revision, &entry.commit) {
        (Some(revision), Some(commit)) => format!(
            "{}@{revision} ({})",
            entry.repo,
            &commit[..commit.len().min(8)]
        ),
        (Some(revision), None) => format!("{}@{revision}", entry.repo),
        _ => match &entry.digest {
            Some(digest) => format!("{} ({})", entry.repo, &digest[..digest.len().min(15)]),
            None => entry.repo.clone(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(source_path: &str) -> InstalledSkill {
        InstalledSkill {
            repo: "https://github.com/unclebob/ub-mode".to_owned(),
            revision: Some("v1.0.0".to_owned()),
            commit: Some("3da62bf3fcfd2034de41f30d920d2739e566171f".to_owned()),
            digest: None,
            source_path: source_path.to_owned(),
            checksum: String::new(),
        }
    }

    #[test]
    fn a_line_ends_with_the_path_of_the_skill_in_its_source() {
        assert_eq!(
            line("docker", 8, &entry("skills/docker")),
            "  docker    https://github.com/unclebob/ub-mode@v1.0.0 (3da62bf3)  skills/docker"
        );
    }

    #[test]
    fn a_skill_at_the_root_of_its_source_leaves_no_trailing_space() {
        assert_eq!(
            line("ub-mode", 7, &entry("")),
            "  ub-mode  https://github.com/unclebob/ub-mode@v1.0.0 (3da62bf3)"
        );
    }
}
