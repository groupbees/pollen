use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use pollen_core::plan::{self, Planned, Problem};

use crate::cli::Options;
use crate::command::{Allow, Context};

/// What checking one config file found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Validation {
    pub path: PathBuf,
    /// How many sources it declares.
    pub sources: usize,
    /// The skills its sources yield, `None` when only the file was checked.
    pub skills: Option<Vec<Planned>>,
    /// The agents its sources yield, `None` when only the file was checked.
    pub agents: Option<Vec<Planned>>,
    /// The selected skills and agents that are invalid, one message each.
    pub problems: Vec<Problem>,
}

/// With several files, every one is checked before the run fails, so a single
/// invocation reports every problem rather than only the first. With one, its
/// error is returned as it is rather than wrapped in a count.
///
/// # Errors
///
/// When a config file is invalid, a source cannot be fetched, or a selected
/// skill or agent is invalid.
pub async fn run(
    options: &Options,
    configs: &[PathBuf],
    config_only: bool,
    pinned: bool,
    allow: Allow,
) -> Result<()> {
    let paths: Vec<PathBuf> = if configs.is_empty() {
        vec![options.config_path()]
    } else {
        configs.to_vec()
    };

    if let [only] = paths.as_slice() {
        return report(&check(options, only, config_only, pinned, allow).await?);
    }

    let mut failures = 0_usize;
    for path in &paths {
        let outcome = check(options, path, config_only, pinned, allow).await;
        if let Err(error) = outcome.and_then(|validation| report(&validation)) {
            tracing::error!("{error:#}");
            failures += 1;
        }
    }

    if failures == 0 {
        Ok(())
    } else {
        bail!("{failures} of {} config file(s) are invalid", paths.len())
    }
}

/// Check the config file at `path`, and unless `config_only` every skill and
/// agent its sources select and the plan of each directory they go to.
///
/// An invalid skill or agent lands in `problems` rather than failing the
/// check, so every one of them is reported.
///
/// # Errors
///
/// When the file is invalid, `pinned` is set and a git source is not pinned
/// to a commit or a `well-known` one does not list every skill with its
/// digest, a source cannot be fetched, or two sources send the same skill
/// name to one directory.
pub async fn check(
    options: &Options,
    path: &Path,
    config_only: bool,
    pinned: bool,
    allow: Allow,
) -> Result<Validation> {
    let context = Context::open_at(options, path)?;

    if pinned {
        let loose = context.config.unpinned();
        if !loose.is_empty() {
            let list = loose
                .iter()
                .map(|repo| repo.label())
                .collect::<Vec<_>>()
                .join(", ");
            bail!(
                "{}: {} source(s) not pinned: {list}. Pin each git `revision` to a full commit SHA, keeping the tag in a comment (`revision: <sha>  # v1.2.3`), and list each skill of a `well-known` source with its `digest`; `pollen autoupdate --freeze` writes both",
                path.display(),
                loose.len()
            );
        }
    }

    let sources = context.config.repos.len();
    if config_only {
        return Ok(Validation {
            path: path.to_owned(),
            sources,
            skills: None,
            agents: None,
            problems: Vec::new(),
        });
    }

    let plan = plan::build(
        &context.config,
        &context.scope,
        &context.fetcher(options, allow),
        allow.content,
    )
    .await
    .with_context(|| path.display().to_string())?;
    Ok(Validation {
        path: path.to_owned(),
        sources,
        skills: Some(plan.skills),
        agents: Some(plan.agents),
        problems: plan.problems,
    })
}

/// Each hook `planned` declares, one per line, so `validate --allow-hooks`
/// shows what it would let through.
fn print_hooks(planned: &plan::Planned) {
    for hook in planned.details.iter().flat_map(|details| &details.hooks) {
        println!("    hook {hook}");
    }
}

fn report(validation: &Validation) -> Result<()> {
    let path = validation.path.display();
    let Some(skills) = &validation.skills else {
        println!("{path}: ok, {} source(s)", validation.sources);
        return Ok(());
    };

    println!("{path}:");
    for skill in skills {
        println!("  {}  {}", skill.name, skill.origin());
        print_hooks(skill);
    }
    for agent in validation.agents.iter().flatten() {
        println!("  {} (agent)  {}", agent.name, agent.origin());
        print_hooks(agent);
    }
    for problem in &validation.problems {
        tracing::error!("{}", problem.message);
    }

    if validation.problems.is_empty() {
        tracing::debug!(
            count = skills.len(),
            "every selected skill and agent is valid"
        );
        Ok(())
    } else {
        bail!("{path}: {}", plan::describe(&validation.problems))
    }
}
