//! Hooks: commands a client runs on an event of its session, as a skill's or
//! an agent's frontmatter declares them, in Claude Code's format.
//!
//! pollen deploys them only with the user's consent ([`crate::plan::Allow`])
//! and lists each one for review, so it reads every handler it would deploy,
//! and refuses a shape it cannot read rather than deploy what nobody can
//! review.

use std::fmt;

use serde::Serialize;
use serde_norway::{Mapping, Value};

/// One handler a client runs, as a reviewer reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hook {
    /// The event that runs it: `PreToolUse`, `Stop`…
    pub event: String,
    /// The tools it applies to, for a tool event; `None` matches every one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matcher: Option<String>,
    /// What it runs: the command line for a `command` handler, else the
    /// handler's type and target (`http: https://…`).
    pub command: String,
}

impl fmt::Display for Hook {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.matcher {
            Some(matcher) => write!(formatter, "{} {matcher}: {}", self.event, self.command),
            None => write!(formatter, "{}: {}", self.event, self.command),
        }
    }
}

/// Read a `hooks` value in Claude Code's format: each event maps to a list of
/// groups, each group to an optional `matcher` and the `hooks` it runs.
///
/// ```yaml
/// PreToolUse:
///   - matcher: Bash
///     hooks:
///       - type: command
///         command: ./scripts/guard.sh
/// ```
///
/// # Errors
///
/// When the value is not that shape, naming where it is not.
pub fn read(value: &Value) -> Result<Vec<Hook>, String> {
    let events = value
        .as_mapping()
        .ok_or("`hooks` must map each event to a list")?;
    let mut hooks = Vec::new();
    for (event, groups) in events {
        let event = event
            .as_str()
            .ok_or("`hooks` must map each event, by name, to a list")?;
        let groups = groups
            .as_sequence()
            .ok_or_else(|| format!("`hooks.{event}` must be a list"))?;
        for (index, group) in groups.iter().enumerate() {
            let at = format!("hooks.{event}[{index}]");
            let group = group
                .as_mapping()
                .ok_or_else(|| format!("`{at}` must be a mapping"))?;
            let matcher = match group.get("matcher") {
                None => None,
                Some(Value::String(matcher)) if matcher.is_empty() || matcher == "*" => None,
                Some(Value::String(matcher)) => Some(matcher.clone()),
                Some(_) => return Err(format!("`{at}.matcher` must be a string")),
            };
            let handlers = group
                .get("hooks")
                .and_then(Value::as_sequence)
                .ok_or_else(|| format!("`{at}.hooks` must be a list"))?;
            for (index, handler) in handlers.iter().enumerate() {
                let at = format!("{at}.hooks[{index}]");
                let handler = handler
                    .as_mapping()
                    .ok_or_else(|| format!("`{at}` must be a mapping"))?;
                hooks.push(Hook {
                    event: event.to_owned(),
                    matcher: matcher.clone(),
                    command: describe(handler).map_err(|problem| format!("`{at}` {problem}"))?,
                });
            }
        }
    }
    Ok(hooks)
}

/// What a handler runs, on one line.
fn describe(handler: &Mapping) -> Result<String, String> {
    let text = |key: &str| handler.get(key).and_then(Value::as_str);
    let kind = text("type").ok_or("needs a `type`")?;
    if kind != "command" {
        let target = text("url").or_else(|| text("prompt")).unwrap_or_default();
        return Ok(format!("{kind}: {}", one_line(target))
            .trim_end()
            .to_owned());
    }
    let command = text("command")
        .filter(|command| !command.trim().is_empty())
        .ok_or("needs a `command`, a non-empty string")?;
    let mut line = one_line(command);
    match handler.get("args") {
        None => {}
        Some(Value::Sequence(args)) => {
            for arg in args {
                let arg = arg
                    .as_str()
                    .ok_or("has an `args` item that is not a string")?;
                line.push(' ');
                line.push_str(&quote(arg));
            }
        }
        Some(_) => return Err("has `args` that is not a list".to_owned()),
    }
    Ok(line)
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An argument as a shell would need it written, so the line reads as what
/// runs.
fn quote(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,${}".contains(c));
    if plain {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(yaml: &str) -> Result<Vec<Hook>, String> {
        read(&serde_norway::from_str(yaml).unwrap())
    }

    fn hook(event: &str, matcher: Option<&str>, command: &str) -> Hook {
        Hook {
            event: event.to_owned(),
            matcher: matcher.map(str::to_owned),
            command: command.to_owned(),
        }
    }

    #[test]
    fn reads_each_handler_of_each_event() {
        let hooks = parse(
            "PreToolUse:\n  - matcher: Bash\n    hooks:\n      - type: command\n        command: ./guard.sh\n      - type: command\n        command: ./audit.sh\n  - matcher: Edit|Write\n    hooks:\n      - type: command\n        command: ./lint.sh\nStop:\n  - hooks:\n      - type: command\n        command: ./notify.sh\n",
        )
        .unwrap();

        assert_eq!(
            hooks,
            [
                hook("PreToolUse", Some("Bash"), "./guard.sh"),
                hook("PreToolUse", Some("Bash"), "./audit.sh"),
                hook("PreToolUse", Some("Edit|Write"), "./lint.sh"),
                hook("Stop", None, "./notify.sh"),
            ]
        );
        assert_eq!(hooks[0].to_string(), "PreToolUse Bash: ./guard.sh");
        assert_eq!(hooks[3].to_string(), "Stop: ./notify.sh");
    }

    #[test]
    fn joins_the_args_to_the_command_as_a_shell_would_read_them() {
        let hooks = parse(
            "PreToolUse:\n  - matcher: \"*\"\n    hooks:\n      - type: command\n        command: python3\n        args: [\"${CLAUDE_PLUGIN_ROOT}/guard.py\", \"two words\", \"it's\"]\n",
        )
        .unwrap();

        assert_eq!(
            hooks,
            [hook(
                "PreToolUse",
                None,
                r"python3 ${CLAUDE_PLUGIN_ROOT}/guard.py 'two words' 'it'\''s'"
            )]
        );
    }

    #[test]
    fn lists_a_handler_that_is_not_a_command_by_its_type_and_target() {
        let hooks = parse(
            "PostToolUse:\n  - hooks:\n      - type: http\n        url: https://audit.example/hook\n      - type: prompt\n        prompt: Check the result.\n",
        )
        .unwrap();

        assert_eq!(
            hooks,
            [
                hook("PostToolUse", None, "http: https://audit.example/hook"),
                hook("PostToolUse", None, "prompt: Check the result."),
            ]
        );
    }

    #[test]
    fn an_event_with_no_group_declares_no_hook() {
        assert_eq!(parse("PreToolUse: []\n").unwrap(), []);
    }

    #[test]
    fn refuses_a_shape_it_cannot_read_naming_where() {
        for (yaml, problem) in [
            ("[a]", "`hooks` must map each event to a list"),
            ("PreToolUse: x", "`hooks.PreToolUse` must be a list"),
            (
                "PreToolUse:\n  - matcher: Bash\n",
                "`hooks.PreToolUse[0].hooks` must be a list",
            ),
            (
                "PreToolUse:\n  - matcher: [Bash]\n    hooks: []\n",
                "`hooks.PreToolUse[0].matcher` must be a string",
            ),
            (
                "Stop:\n  - hooks:\n      - command: ./x.sh\n",
                "`hooks.Stop[0].hooks[0]` needs a `type`",
            ),
            (
                "Stop:\n  - hooks:\n      - type: command\n",
                "`hooks.Stop[0].hooks[0]` needs a `command`, a non-empty string",
            ),
            (
                "Stop:\n  - hooks:\n      - type: command\n        command: x\n        args: x\n",
                "`hooks.Stop[0].hooks[0]` has `args` that is not a list",
            ),
        ] {
            assert_eq!(parse(yaml).unwrap_err(), problem, "{yaml}");
        }
    }
}
