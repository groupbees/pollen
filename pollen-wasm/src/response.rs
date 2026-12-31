//! What a run answers.

use pollen_core::plan::{Plan, Planned};
use pollen_core::state::Kind;
use pollen_core::update::{Action, Report};
use serde::Serialize;

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Response {
    /// Nothing was done: the host fetches these, then runs the request again
    /// with them added to its `sources`.
    Missing {
        sources: Vec<Needed>,
    },
    Updated {
        dry_run: bool,
        directories: Vec<Directory>,
    },
    /// The config selects these; it is valid when `problems` is empty.
    Validated {
        skills: Vec<Selected>,
        agents: Vec<Selected>,
        problems: Vec<Problem>,
    },
    Failed {
        error: String,
    },
}

/// A source the host has to fetch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Needed {
    /// The files of a repository at `revision`.
    Git {
        url: String,
        revision: String,
        /// The version the config says the revision is, which only the host
        /// can check against the repository's tags.
        #[serde(skip_serializing_if = "Option::is_none")]
        release: Option<String>,
    },
    /// The body of a URL, refused beyond `max_bytes`.
    Download { url: String, max_bytes: u64 },
}

/// What an update did in one directory.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Directory {
    pub path: String,
    pub kind: Kind,
    pub changes: Vec<Change>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    pub action: &'static str,
    #[serde(flatten)]
    pub entry: Selected,
}

/// A skill or an agent.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Selected {
    pub name: String,
    /// Where it comes from; absent for a removal.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub origin: String,
    /// What an agent's frontmatter grants, as the CLI prints it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub grants: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub kind: Kind,
    pub message: String,
}

impl Response {
    pub(crate) fn updated(report: &Report, dry_run: bool) -> Self {
        let directories = report
            .summaries
            .iter()
            .map(|summary| Directory {
                path: summary.target.display().to_string(),
                kind: summary.kind,
                changes: summary
                    .changes
                    .iter()
                    .map(|change| Change {
                        action: action(change.action),
                        entry: Selected {
                            name: change.name.clone(),
                            origin: change.origin.clone(),
                            grants: grants(change.details.as_ref()),
                        },
                    })
                    .collect(),
            })
            .collect();
        Self::Updated {
            dry_run,
            directories,
        }
    }

    pub(crate) fn validated(plan: &Plan) -> Self {
        let selected = |entries: &[Planned]| {
            entries
                .iter()
                .map(|planned| Selected {
                    name: planned.name.clone(),
                    origin: planned.origin(),
                    grants: grants(planned.details.as_ref()),
                })
                .collect()
        };
        Self::Validated {
            skills: selected(&plan.skills),
            agents: selected(&plan.agents),
            problems: plan
                .problems
                .iter()
                .map(|problem| Problem {
                    kind: problem.kind,
                    message: problem.message.clone(),
                })
                .collect(),
        }
    }
}

fn grants(details: Option<&pollen_core::agent::Details>) -> String {
    details.map(ToString::to_string).unwrap_or_default()
}

const fn action(action: Action) -> &'static str {
    match action {
        Action::Added => "added",
        Action::Updated => "updated",
        Action::Unchanged => "unchanged",
        Action::Removed => "removed",
    }
}
