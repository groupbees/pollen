# 0007. Run the core in WebAssembly by request

- **Status**: proposed
- **Date**: 2026-12-31

## Context

[ADR 0006](0006-extract-a-platform-neutral-core-crate.md) leaves a WebAssembly
host two things to provide: the filesystem, through `wasm32-wasip1`, and the
sources, through `Materializer`. The host in view is a web IDE
([#138](https://github.com/groupbees/pollen/issues/138)), whose network is
asynchronous. A WASI preview 1 module is not: a call to its host returns with
the answer or not at all.

`wasm-bindgen`, which bridges the two for `wasm32-unknown-unknown`, does not
support WASI targets. Importing host functions or exporting ours by hand takes
`unsafe`, which the workspace forbids.

## Decision

A workspace member, `pollen-wasm`, is a WASI command: one JSON request on
stdin, one JSON response on stdout.

- **It never waits for the host.** A run that lacks sources lists them and
  ends; the host fetches them and runs the request again with the answers. The
  crate's `Materializer` only looks answers up.
- **Everything missing is listed at once**, so a host fetches in parallel. An
  index has to be read before its artifacts are known, which makes three runs
  the most a config takes.
- **Nothing is written to the project until nothing is missing.**
- **Files are exchanged through the filesystem**, never inside the JSON.
- **The core keeps the verification** of `well-known` artifacts. For git, the
  module refuses a commit other than the pinned one, and leaves to the host
  what takes the repository to check.
- **The crate holds no `cfg` gate**: it builds and is tested on every platform.
- **`pollen.mjs` is the host's half of the loop**, without dependencies.

## Consequences

- Any WASI preview 1 host can run it, in a browser or not, without JavaScript
  Promise Integration.
- Each run starts over: it parses the config, and the index, again. Both are
  small next to the downloads.
- The JSON is a contract once a release ships it.
- The command line of `pollen` is not available: it is defined with the fetching
  code. A web terminal needs its parsing moved, or its own.

## Alternatives considered

- **Host functions imported by the module**: a direct `Materializer`, but
  `unsafe` in the workspace, and an asynchronous host has to suspend the module
  (JavaScript Promise Integration, or Asyncify and its larger binary).
- **`wasm-bindgen` on `wasm32-unknown-unknown`**: a typed JavaScript API, but
  the core has no filesystem there.
- **The `pollen` crate built for WASI**: the whole command line, but `cfg` gates
  across the fetching code and no remote source, which is what ADR 0006 set out
  to avoid.
