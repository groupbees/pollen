---
title: Python
description: Drive pollen from Python with the pollen-skills package, which returns typed results instead of printing them.
sidebar:
  order: 5
---

The `pollen-skills` package runs pollen inside Python. Every command is a
function that returns frozen dataclasses instead of printing, and raises
`pollen.PollenError` when it fails. The engine is the CLI's own Rust code,
compiled into the package, so the behaviour is the same.

## Installation

Python ≥ 3.11 and `git` on `PATH`:

```sh
pip install pollen-skills
```

Or, in a uv project:

```sh
uv add pollen-skills
```

Wheels are published for Linux (glibc and musl), macOS and Windows, on x86_64
and arm64. On any other platform, pip builds the package from source, which
needs Rust ≥ 1.97.1. The package imports as `pollen`.

## Command line

The package also installs the `pollen` command, the same CLI as the binary:

```sh
pollen update
python -m pollen update   # through the interpreter, with no script on PATH
```

`--log-filter` and `--log-format` apply to the command only: the functions
[log through `logging`](#errors-logging-and-interrupts).

To get the command alone, outside any project, install it as a tool:
`uv tool install pollen-skills` or `pipx install pollen-skills`.

## Deploying

```python
import pollen

report = pollen.update(config="pollen.yaml")
for summary in report.summaries:
    for change in summary.changes:
        print(summary.target, change.action, change.name, change.origin)
```

`update` returns a `Report` with one `Summary` per directory it visited, whose
`kind` is `pollen.Kind.SKILLS` or `pollen.Kind.AGENTS`. Each change has an
`action`, a `pollen.Action` that compares equal to its value (`"added"`,
`"updated"`, `"unchanged"`, `"removed"`); the change of an agent also carries
`details`, a `pollen.AgentDetails` with the `tools`, `model` and `permission`
its frontmatter sets, its `hooks`, a list of `pollen.Hook` (`event`,
`matcher`, `command`), and whether it declares `mcp_servers`. A skill
declaring hooks carries `details` too, with only `hooks` set.
A skill or an agent declaring hooks raises `pollen.PollenError` unless
`allow_hooks=True` (see [Usage](/guides/usage/)). `report.count(action)`
totals one action across every target:

```python
preview = pollen.update(dry_run=True)
if preview.count(pollen.Action.REMOVED):
    ...
```

## Options

Every function takes keyword arguments only, except `show`'s `repo`. These
work like the CLI's global flags:

| Argument | CLI flag | Default |
| --- | --- | --- |
| `config` | `--config` | `pollen.yaml`, from the working directory |
| `global_` | `--global` | `False`; cannot be combined with `config` |
| `targets` | `--target` | each entry's `clients` or `targets`, else the top-level `clients`; skills only, so a call with it deploys no agent |
| `clients` | `--client` | every client; keeps only the skills and agents the config sends to these clients: `"claude-code"`, `"opencode"` or `"all"`, and not with `targets` |
| `cache_dir` | `--cache-dir` | the user cache directory |
| `offline` | `--offline` | `False` |
| `credentials_file` | `--credentials-file` | the user-level credentials file, which may be absent; taken by `update`, `validate`, `outdated` and `autoupdate` |

Paths can be `str` or `pathlib.Path`. The package does not read the
`POLLEN_*` [environment variables](/reference/environment-variables/): pass
the arguments instead.

## Functions

| Function | CLI equivalent | Returns |
| --- | --- | --- |
| `update(dry_run=False, force=False, allow_hidden_characters=False, allow_hooks=False, allow_unpublished_revision=False)` | `pollen update` | `Report` |
| `list_installed()` | `pollen list` | `list[Deployed]`, one per directory an update visits |
| `validate(config_only=False, pinned=False, allow_hidden_characters=False, allow_hooks=False, allow_unpublished_revision=False)` | `pollen validate` | `Validation` |
| `outdated(min_release_age=None)` | `pollen outdated` | `list[SourceStatus \| DigestStatus]` |
| `autoupdate(freeze=False, dry_run=False, min_release_age=None)` | `pollen autoupdate` | `AutoupdateOutcome` |
| `migrate(dry_run=False)` | `pollen config migrate` | `Migration` |
| `show(repo, revision=None, path=None, agents=None)` | `pollen show` | `Listing` |
| `schema()` | `pollen schema` | the JSON Schema, as a `str` |

`validate` checks one config file. It raises `PollenError` when the file is
invalid or a selected skill or agent is, with every offending one in the
message, and the client whose rule an agent breaks. Otherwise it returns the
skills and agents the config selects, or `skills=None` and `agents=None` with
`config_only=True`.

`list_installed` returns one `Deployed` per directory, whose `kind` says
whether its entries are in `skills` or in `agents`.

`outdated` and `autoupdate` ask each remote for its tags and each
`discovery` origin for its index, so they take no `offline` argument.
`outdated` returns a `SourceStatus` per git source and a `DigestStatus` per
skill listed under a `discovery` origin; `autoupdate`'s outcome lists the
moved revisions in `bumps` and the written digests in `digests`. `autoupdate` rewrites `pollen.yaml` unless `dry_run`;
`outcome.written` says whether it did. `min_release_age` is a
`datetime.timedelta`, the `--min-release-age` of the command line; the newest
release it leaves out is the status's `pending`, with its `age`.

`show` lists invalid skills with their `error` set, as the CLI does, instead
of raising. `agents` takes `(path, client)` pairs, the `--agents CLIENT:PATH`
of the command line: the agent files directly under each path are listed in
`listing.agents`, checked against that client's rules.

The types are documented in the package itself: `help(pollen.Listing)`, or
your editor, since the package ships type stubs.

## Errors, logging and interrupts

A failed command raises `pollen.PollenError`, whose message is the full error
chain the CLI would print:

```python
try:
    pollen.update()
except pollen.PollenError as error:
    print(f"pollen failed: {error}")
```

pollen logs through Python's `logging`, under the `pollen` logger, with one
child logger per Rust module (`pollen.update`). Configure it like any
other logger, before or after the import:

```python
import logging

logging.getLogger("pollen").setLevel(logging.INFO)
```

Commands release the GIL while they run, so other threads keep going. Ctrl-C
raises `KeyboardInterrupt` and stops the command, leaving the target
directories as the CLI leaves them when interrupted.
