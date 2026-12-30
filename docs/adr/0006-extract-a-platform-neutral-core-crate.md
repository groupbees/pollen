# 0006. Extract a platform-neutral core crate

- **Status**: proposed
- **Date**: 2026-12-30

## Context

The `pollen` crate holds both the rules (what a config means, which skill is
valid, what each directory should hold) and what fetches the sources: the
`git` command, reqwest, credential helpers, signals. A web IDE wants pollen in
the browser, with sources fetched by the host and an API callable from
JavaScript ([#138](https://github.com/groupbees/pollen/issues/138)).

WebAssembly has no processes and no sockets, so compiling the whole crate for
it takes `cfg` gates and stand-ins across the fetching code, and yields a
build that refuses every remote source. Most of the other modules depend on
nothing platform-specific: `reqwest::Url` to normalize an origin and `dirs` to
find the home directory are the exceptions.

## Decision

A workspace member, `pollen-core`, holds the config, its schema, the skill and
agent rules, discovery, the plan, the deployment, the state file, and what
makes a `well-known` source trustworthy: reading its index, selecting from it,
checking each digest and unpacking the artifact.
`pollen` keeps git, HTTP, credentials, signals, the subcommands and the CLI,
and depends on the core. `pollen-py` depends on both.

```mermaid
flowchart LR
    py["pollen-py"] -->|"commands, CLI"| pollen["pollen"]
    py -->|"result types"| core["pollen-core"]
    pollen -->|"implements Materializer"| core
    pollen -->|"spawns"| git["git"]
    pollen -->|"HTTPS"| origin["well-known origin"]
```

- **`Materializer` is the boundary.** It receives a validated `Repo` and
  returns a directory. Credentials, the cache and offline mode belong to the
  implementation, so the core never sees a token. It stays async, and its
  future no longer has to be `Send`, which a browser's futures are not.
- **The core verifies `well-known` artifacts, the host downloads them.** The
  host hands over the bytes; HTTP, credentials and the cache stay on its side.
  No host rewrites an integrity check.
- **`outdated` and `autoupdate` stay in `pollen`**, without a second trait for
  listing tags: only one implementation of it exists.
- **The core picks no async runtime.** It awaits the host's future and nothing
  else.
- **The core writes through `std::fs`.**
- **The host hands over the user's directories**, as `UserDirs`: the core
  reads neither `HOME` nor `XDG_CONFIG_HOME`.
- **The core has its own options**, `UpdateOptions` and the checks it can
  relax. `cli::Options` and what concerns fetching stay in `pollen`.
- **Only what another crate uses is public.** The copy and the fingerprint of
  a tree, the hidden-character scan and the serde shapes of the config are
  private to the core.
- **The crate is not published** (`publish = false`), and shares the workspace
  version.

## Consequences

- Another host deploys skills by implementing one trait, with no `cfg` gate in
  the core. CI lints the core for `wasm32-wasip1` and `wasm32-unknown-unknown`,
  so a dependency tied to a platform fails there.
- Compiling is not running. On `wasm32-unknown-unknown`, the target of
  `wasm-bindgen`, every `std::fs` call fails, so a host there cannot load a
  config or deploy. It runs the core on `wasm32-wasip1` with a filesystem the
  host provides, or the core first gains a filesystem boundary.
- The core depends on `tar`, `zip` and `flate2`, which build for both
  WebAssembly targets, even for a host that reads no `well-known` source.
- `Materializer` still trusts its implementation: a host that skips the core's
  check gets no error.
- A type has one path: Rust code that imported `pollen::config` imports
  `pollen_core::config`.
- The core's log targets start with `pollen_core`. The Python bindings rename
  them, so they stay under the `pollen` logger.

## Alternatives considered

- **`cfg` gates inside `pollen`**: no new crate, but each fetching module
  keeps two variants, and a host still cannot provide its own sources.
- **A filesystem trait in the core**: it would open `wasm32-unknown-unknown`,
  at the cost of reworking the staging and the renames that keep an install
  atomic, with no host yet to say which operations it can offer.
- **`pollen` re-exporting the core's modules**: existing imports would keep
  working, but every type would have two paths and the boundary would not show
  in the code that crosses it.
