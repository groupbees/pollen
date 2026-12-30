# 0005. Deploy agent hooks from one source, with consent

- **Status**: accepted
- **Date**: 2026-12-31

## Context

A hook is a command a client runs on an event of its session: before a tool
call, after one, when a prompt is submitted. Teams use them as guardrails:
block `rm -rf`, `git push --force`, a secret in a command. Like skills, they
are copied between projects by hand, with no pinning and no review, and a
team on two clients maintains them twice.

pollen already deploys hooks without saying so. A Claude Code agent's
frontmatter can carry `hooks`, and [ADR 0004](0004-deploy-agent-definitions-verbatim-per-client.md)
deploys that file verbatim. `show` mentions the key, and nothing asks for
consent.

ADR 0004 limits pollen to "a single file of prompt text, holding no state".
A hook is neither: it is code, usually a script next to a config file.

What the clients load, as tested ([#137](https://github.com/groupbees/pollen/issues/137)):

| | Claude Code 2.1.358 | Copilot CLI 1.0.129 |
| --- | --- | --- |
| Where | a plugin directory (`.claude-plugin/plugin.json`, `hooks/hooks.json`) under `.claude/skills/` or `~/.claude/skills/` | `.github/hooks/*.json`, `~/.copilot/hooks/*.json` |
| Envelope | `{"hooks": <map>}` | `{"version": 1, "hooks": <map>}` |
| Event map | `PreToolUse: [{matcher, hooks: [{type, command}]}]` | the same map, under Claude Code's event names |
| On stdin | `tool_name`, `tool_input` | the same, for Claude Code's event names |
| Deny | exit 2, reason on stderr | exit 2 |
| Script directory | `${CLAUDE_PLUGIN_ROOT}` | `$COPILOT_HOOK_DIR`, the hook file's directory; `CLAUDE_PLUGIN_ROOT` is unset |
| Handler | `command`, with optional `args` | `command`, a shell line: `args` is ignored, and the hook then runs without its script and passes |
| Project gate | workspace trust | trusted folder |

The settings files (`settings.json`, `.github/copilot/settings.json`) also take
hooks. They are shared files holding everything else, which pollen does not edit.

[Agent Plugins 1.1](https://agent-plugins.org/specification) standardizes
hooks, but no client loads it from a directory, Claude Code does not load it
at all, and its deny is a JSON output rather than exit 2.

## Decision

**Scope.** ADR 0004's scope widens to hook sets: a directory that a client
reads from a place it knows, holding an event map and the scripts it runs.
pollen still never edits a shared file, and owns whole entries recorded in
its state file.

**Consent.** Deploying any hook takes `--allow-hooks` (`POLLEN_ALLOW_HOOKS`,
`allow_hooks=` in Python). This covers a `hooks:` entry, and the `hooks` key
in an agent's or a skill's frontmatter. Without it, the run fails, naming each
hook it would have deployed. This is the rule for invisible characters
(`plan::Allow`), and it is checked in the core. It is a run setting, not a key
of `pollen.yaml`: a pull request editing the config cannot grant itself the
consent, as with unpublished revisions (#131). Each client's own gate stays
on top.

**One source.** A hook set is a directory holding `hooks.json`, the event map in
Claude Code's format, and the files it runs. A git or `local` entry declares
hook sets under `hooks:`, beside `skills:` and `agents:`. Each item takes a
`path`, an optional `exclude`, and `clients` or `targets`, as in ADR 0004.
Under [ADR 0003](0003-version-the-config-format.md), this is a new optional key
of version 2. `discovery` origins stay skills-only.

**One envelope per client.** The event map and the files are copied byte for
byte. pollen generates only the wrapper each client loads:

| Client | Project | User | Generated |
| --- | --- | --- | --- |
| `claude-code` | `.claude/skills/<name>/` | `~/.claude/skills/<name>/` | `.claude-plugin/plugin.json` (`name` from the entry, `version` from the tag or the commit); `hooks/hooks.json` = `{"hooks": <map>}` |
| `copilot` | `.github/hooks/<name>.json` + `.github/hooks/<name>/` | `~/.copilot/hooks/<name>.json` + `~/.copilot/hooks/<name>/` | `{"version": 1, "hooks": <map>}` |

For Copilot, pollen also makes two rewrites in the map, and only these two:

- `${CLAUDE_PLUGIN_ROOT}` becomes `$COPILOT_HOOK_DIR/<name>`. The path stays
  relative to the hook file and is resolved at run time, so the file holds no
  absolute path.
- a handler's `command` becomes `bash`. Copilot then runs it in bash on every
  system, like Claude Code, instead of PowerShell on Windows, where the
  variable is spelled differently.

**The common subset.** An entry sending a hook set to several clients may use
only what they all run the same way. Anything else is refused, with a message
naming the field:

- events: `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`,
  `Stop`;
- a matcher on Claude Code's tool names;
- handlers: `type: command` with a `command` line, and no other field.

A hook set sent to a single client is copied as written, wrapped for that
client. A script's output cannot be checked, so the guide documents the
portable contract: deny with exit 2 and a reason on stderr. The JSON outputs
differ between the clients.

**Clients are data.** The client table gains a hook column. Copilot becomes a
row, `copilot`: hooks as above, skills in `.agents/skills`, which it reads and
shares with OpenCode. Its agent directory (`.github/agents`, `.agent.md`) is
checked and added in the change that brings the row.

**State.** A hook set for Claude Code lives in a skill directory, so the state
file of a skill directory records the kind of each entry, skill or hook set.
`list`, `outdated` and pruning use it, and the state version moves to 3. A
Copilot hook directory has a state file of kind `hooks`. Each of its entries
owns the `<name>.json` and `<name>/` pair. Staging uses a dot-prefixed name
with no `.json`, so neither client loads a half-written hook.

**Review.** `show`, `validate` and the `update` summary list each hook: its
event, its matcher and its command line. This applies to hook sets and to
frontmatter hooks.

## Consequences

- One config deploys the same guardrails to Claude Code and Copilot, with the
  pinning, ownership and pruning skills have.
- An agent or skill whose frontmatter declares hooks stops deploying until
  the run passes `--allow-hooks`. That is a visible change on upgrade, and the
  release notes must say so.
- A CI running `pollen update` with hooks must set `POLLEN_ALLOW_HOOKS`: the
  consent is given once, where the run is defined.
- A hook set for several clients is limited to the common subset. A team that
  needs a client's JSON outputs keeps one hook set per client.
- In Copilot, a project hook runs only in a trusted folder, and in Claude
  Code only in a trusted workspace. A user-level hook set runs everywhere.
- A hook directory in `.claude/skills` holds no `SKILL.md`. Copilot CLI skips
  it without a warning. VS Code and OpenCode also read that directory, and
  the change that deploys hook sets checks them first.
- An older pollen cannot read a state file of version 3 and stops until it is
  upgraded.
- Copilot hooks need bash, which on Windows means Git Bash. Claude Code
  makes the same assumption.

## Alternatives considered

- **Editing `settings.json` and its Copilot equivalent**: both clients load
  hooks from there, but the files are shared and hold everything else.
  pollen owns whole entries, never part of a file.
- **Agent Plugins as the source format**: no client loads it from a directory,
  Claude Code does not load it at all, and its scripts deny through a JSON
  output that Claude Code and Copilot ignore.
- **Translating between client formats**: the two clients already share the
  event map. Only the wrapper and the script directory differ, and
  generating those keeps the content as the author wrote it.
- **`command` + `args`**: Claude Code honours it, but Copilot ignores `args`
  without a warning. A guardrail would then deploy as a hook that runs and
  allows everything.
- **Absolute script paths written at deploy time**: the project file would
  hold a path from one machine, and a copied checkout would run a script
  that is no longer there.
- **A config key granting consent**: a pull request could switch it on in the
  file it edits.
- **Skipping hooks with a warning when consent is missing**: an agent would
  deploy without the guardrail its author attached, and the run would still
  succeed.
