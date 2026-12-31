# pollen-wasm

pollen for a WebAssembly host, such as a web IDE: a `wasm32-wasip1` command on
top of [pollen-core](../pollen-core/). The host mounts the filesystem and
fetches the sources; the module decides, verifies and deploys. Why it works
this way: [ADR 0007](../docs/adr/0007-run-the-core-in-webassembly-by-request.md).

It is not released yet. Build it, then run it under any WASI preview 1 host:

```sh
task build:wasm
```

## A run

The module reads one JSON request on stdin, writes one JSON response on stdout
and exits, with status 1 when the response is `failed`. Logs go to stderr.
Paths are those of the filesystem the host mounts.

```json
{ "command": "update", "config": "pollen.yaml", "unpackDir": "/fetched" }
```

When it lacks sources, it writes nothing and lists them:

```json
{
  "status": "missing",
  "sources": [
    { "type": "git", "url": "https://host.example/a", "revision": "v1.0.0" },
    { "type": "download", "url": "https://host.example/index.json", "maxBytes": 8388608 }
  ]
}
```

The host fetches them, however long it takes, then sends the request again with
the answers in `sources`:

```json
{
  "command": "update",
  "unpackDir": "/fetched",
  "sources": {
    "git": [
      {
        "url": "https://host.example/a",
        "revision": "v1.0.0",
        "root": "/fetched/a",
        "commit": "0123456789abcdef0123456789abcdef01234567"
      }
    ],
    "downloads": [
      { "url": "https://host.example/index.json", "path": "/fetched/index.json" }
    ]
  }
}
```

A discovery index names artifacts the module could not ask for before reading
it, so a config with one takes a second round. [pollen.mjs](pollen.mjs) is that
loop in JavaScript: give it a request and three functions, `execute`,
`checkout` and `download`.

## The request

| Field | Meaning |
| --- | --- |
| `command` | `update`, or `validate`, which writes nothing in the project |
| `config` | The config file, `pollen.yaml` by default |
| `targets`, `clients`, `force`, `dryRun`, `allowHiddenCharacters` | The CLI options of the same name |
| `global` | Deploy into the user's client directories. Unlike the CLI's `--global`, it does not change which config is read |
| `unpackDir` | An existing directory to unpack artifacts into, emptied of them at the end; required by a `well-known` source |
| `sources` | What the host fetched so far |

`--global` and a leading `~` need the `HOME` environment variable, and
`XDG_CONFIG_HOME` is read as by the CLI. Without `HOME`, a run that needs it
fails before asking for any source.

## The response

| `status` | Fields |
| --- | --- |
| `missing` | `sources`: what to fetch |
| `updated` | `dryRun`, and `directories`: for each, its `path`, its `kind` and its `changes` (`action`, `name`, `origin`, and for an agent what it `grants`) |
| `validated` | `skills`, `agents`, and `problems`, empty when the config is valid |
| `failed` | `error` |

## What the host is trusted with

The module checks each artifact against the digest of its index, and that a git
revision written as a commit was answered with that commit. It cannot check the
rest, which is the host's to do:

- resolve a tag or a branch to the right commit, and fail rather than guess;
- check that a commit belongs to the repository, and to the `release` the
  request names, as `pollen` does;
- stop a download at `maxBytes`;
- keep its credentials: the module never needs one.
