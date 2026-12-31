from datetime import timedelta
from os import PathLike
from typing import Literal, TypeAlias

from pollen._types import (
    AutoupdateOutcome,
    Deployed,
    DigestStatus,
    Listing,
    Migration,
    Report,
    SourceStatus,
    Validation,
)

StrPath: TypeAlias = str | PathLike[str]
Client: TypeAlias = Literal["claude-code", "opencode", "all"]
AgentClient: TypeAlias = Literal["claude-code", "opencode"]

class PollenError(Exception):
    """A pollen command failed."""

def update(
    *,
    config: StrPath | None = None,
    global_: bool = False,
    targets: list[StrPath] | None = None,
    clients: list[Client] | None = None,
    cache_dir: StrPath | None = None,
    offline: bool = False,
    credentials_file: StrPath | None = None,
    dry_run: bool = False,
    force: bool = False,
    allow_hidden_characters: bool = False,
    allow_hooks: bool = False,
    allow_unpublished_revision: bool = False,
) -> Report:
    """Install, refresh and prune the skills and agents the config declares."""

def list_installed(
    *,
    config: StrPath | None = None,
    global_: bool = False,
    targets: list[StrPath] | None = None,
    clients: list[Client] | None = None,
    cache_dir: StrPath | None = None,
    offline: bool = False,
) -> list[Deployed]:
    """The skills and agents pollen manages in each directory an update visits."""

def validate(
    *,
    config: StrPath | None = None,
    global_: bool = False,
    targets: list[StrPath] | None = None,
    clients: list[Client] | None = None,
    cache_dir: StrPath | None = None,
    offline: bool = False,
    credentials_file: StrPath | None = None,
    config_only: bool = False,
    pinned: bool = False,
    allow_hidden_characters: bool = False,
    allow_hooks: bool = False,
    allow_unpublished_revision: bool = False,
) -> Validation:
    """Check the config and, unless `config_only`, every skill and agent it selects."""

def outdated(
    *,
    config: StrPath | None = None,
    global_: bool = False,
    targets: list[StrPath] | None = None,
    clients: list[Client] | None = None,
    cache_dir: StrPath | None = None,
    credentials_file: StrPath | None = None,
    min_release_age: timedelta | None = None,
) -> list[SourceStatus | DigestStatus]:
    """Where each git source and each listed `well-known` skill stands."""

def autoupdate(
    *,
    config: StrPath | None = None,
    global_: bool = False,
    targets: list[StrPath] | None = None,
    clients: list[Client] | None = None,
    cache_dir: StrPath | None = None,
    credentials_file: StrPath | None = None,
    freeze: bool = False,
    dry_run: bool = False,
    min_release_age: timedelta | None = None,
) -> AutoupdateOutcome:
    """Move every git source to its newest release, and every pinned skill to its digest."""

def migrate(
    *,
    config: StrPath | None = None,
    global_: bool = False,
    dry_run: bool = False,
) -> Migration:
    """Rewrite the config file in the newest format version."""

def show(
    repo: str,
    *,
    revision: str | None = None,
    path: StrPath | None = None,
    agents: list[tuple[StrPath, AgentClient]] | None = None,
    cache_dir: StrPath | None = None,
    offline: bool = False,
) -> Listing:
    """List the skills a git source provides, and the agents of each `(path, client)`."""

def schema() -> str:
    """The JSON Schema for `pollen.yaml`, as a JSON document."""

def main() -> int:
    """Run the `pollen` command line on `sys.argv` and return its exit status."""
