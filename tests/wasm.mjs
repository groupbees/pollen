// Run the WebAssembly build of pollen under Node's WASI, each test on a
// throwaway project: node tests/wasm.mjs <pollen-wasm.wasm>

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterEach, beforeEach, describe, it } from "node:test";
import { WASI } from "node:wasi";

import { run } from "../pollen-wasm/pollen.mjs";

const path = process.argv[2];
if (!path) {
  console.error("Usage: node tests/wasm.mjs <pollen-wasm.wasm>");
  process.exit(2);
}
const module = await WebAssembly.compile(readFileSync(path));

const COMMIT = "0123456789abcdef0123456789abcdef01234567";
const ORIGIN = "https://skills.example";
const INDEX = `${ORIGIN}/.well-known/agent-skills/index.json`;
const LOCAL = "version: 2\nrepos:\n  - repo: local\n    skills:\n      - path: skills/hello\n";
const WELL_KNOWN = `version: 2\ndiscovery:\n  - url: ${ORIGIN}\n`;

const skill = (name) => `---\nname: ${name}\ndescription: Does ${name}.\n---\n`;
const digest = (body) => `sha256:${createHash("sha256").update(body).digest("hex")}`;

let work;
let project;
let fetched;

beforeEach(() => {
  work = mkdtempSync(join(tmpdir(), "pollen-wasm-"));
  project = join(work, "project");
  fetched = join(work, "fetched");
  mkdirSync(project);
  mkdirSync(fetched);
});

afterEach(() => rmSync(work, { recursive: true, force: true }));

function write(file, body) {
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, body);
}

/** One run of the module: the project is its `/`, what the host fetches its `/fetched`. */
async function execute(stdin, env) {
  const files = ["stdin", "stdout", "stderr"].map((name) => join(work, name));
  writeFileSync(files[0], stdin);
  const [input, output, errors] = files.map((file, index) => openSync(file, index ? "w" : "r"));
  try {
    const wasi = new WASI({
      version: "preview1",
      args: ["pollen-wasm"],
      env,
      preopens: { "/": project, "/fetched": fetched },
      stdin: input,
      stdout: output,
      stderr: errors,
    });
    const instance = await WebAssembly.instantiate(module, wasi.getImportObject());
    const status = wasi.start(instance);
    const stdout = readFileSync(files[1], "utf8");
    assert.equal(status, JSON.parse(stdout).status === "failed" ? 1 : 0, readFileSync(files[2], "utf8"));
    return stdout;
  } finally {
    for (const descriptor of [input, output, errors]) closeSync(descriptor);
  }
}

/** Run `request` on `config`; the host serves `repositories` and `bodies`, by URL. */
async function pollen(config, request, { repositories = {}, bodies = {}, env = {} } = {}) {
  write(join(project, "pollen.yaml"), config);
  const asked = [];
  let count = 0;
  const response = await run(
    { command: "update", unpackDir: "/fetched", ...request },
    {
      execute: (stdin) => execute(stdin, env),
      async checkout({ url }) {
        asked.push(url);
        const root = `git-${count++}`;
        for (const [file, body] of Object.entries(repositories[url])) write(join(fetched, root, file), body);
        return { root: `/fetched/${root}`, commit: COMMIT };
      },
      async download({ url }) {
        asked.push(url);
        const file = `download-${count++}`;
        write(join(fetched, file), bodies[url]);
        return { path: `/fetched/${file}`, contentType: "text/plain; charset=utf-8" };
      },
    },
  );
  return { response, asked };
}

const deployed = (...parts) => readFileSync(join(project, ...parts, "SKILL.md"), "utf8");
const actions = ({ response }) => {
  assert.equal(response.status, "updated", response.error);
  return response.directories.map(({ path, changes }) => [path, ...changes.map(({ action, name }) => `${action} ${name}`)]);
};

describe("the WebAssembly build", () => {
  it("deploys a local skill, then finds it unchanged, then prunes it", async () => {
    write(join(project, "skills/hello/SKILL.md"), skill("hello"));
    write(join(project, "skills/bye/SKILL.md"), skill("bye"));

    const first = await pollen(LOCAL, {});
    const second = await pollen(LOCAL, {});
    const third = await pollen(LOCAL.replace("hello", "bye"), {});

    assert.deepEqual(actions(first), [
      [".claude/skills", "added hello"],
      [".agents/skills", "added hello"],
    ]);
    assert.deepEqual(actions(second)[0], [".claude/skills", "unchanged hello"]);
    assert.deepEqual(actions(third)[0], [".claude/skills", "added bye", "removed hello"]);
    assert.equal(deployed(".claude/skills/bye"), skill("bye"));
    assert.ok(!existsSync(join(project, ".claude/skills/hello")));
  });

  it("replaces a skill whose source changed", async () => {
    write(join(project, "skills/hello/SKILL.md"), skill("hello"));
    await pollen(LOCAL, {});
    write(join(project, "skills/hello/SKILL.md"), `${skill("hello")}More.\n`);

    const second = await pollen(LOCAL, {});

    assert.deepEqual(actions(second)[0], [".claude/skills", "updated hello"]);
    assert.equal(deployed(".claude/skills/hello"), `${skill("hello")}More.\n`);
  });

  it("deploys git sources the host checks out, and records their commit", async () => {
    const url = "https://git.example/a.git";
    const config = `version: 2\nrepos:\n  - repo: ${url}\n    revision: v1.0.0\n    skills:\n      - path: skills\n        recurse: true\n`;

    const result = await pollen(config, {}, { repositories: { [url]: { "skills/hello/SKILL.md": skill("hello") } } });

    assert.deepEqual(actions(result)[0], [".claude/skills", "added hello"]);
    assert.deepEqual(result.asked, [url]);
    const state = readFileSync(join(project, ".claude/skills/.pollen.json"), "utf8");
    assert.match(state, new RegExp(COMMIT));
  });

  it("deploys the skills of an index, downloaded in two rounds", async () => {
    const entries = ["hello", "bye"].map((name) => ({
      name,
      type: "skill-md",
      url: `/files/${name}.md`,
      digest: digest(skill(name)),
    }));
    const bodies = {
      [INDEX]: JSON.stringify({ $schema: "https://schemas.agentskills.io/discovery/0.2.0/schema.json", skills: entries }),
      [`${ORIGIN}/files/hello.md`]: skill("hello"),
      [`${ORIGIN}/files/bye.md`]: skill("bye"),
    };

    const result = await pollen(WELL_KNOWN, {}, { bodies });

    assert.deepEqual(actions(result)[0], [".claude/skills", "added bye", "added hello"]);
    assert.equal(result.asked[0], INDEX);
    assert.equal(result.asked.length, 3);
    assert.equal(deployed(".agents/skills/hello"), skill("hello"));
    assert.deepEqual(
      readdirSync(fetched).filter((name) => !name.startsWith("download-")),
      [],
    );
  });

  it("deploys under HOME, and fails without it", async () => {
    write(join(project, "skills/hello/SKILL.md"), skill("hello"));

    const refused = await pollen(LOCAL, { global: true });
    assert.equal(refused.response.status, "failed");
    assert.match(refused.response.error, /set HOME/);
    assert.deepEqual(readdirSync(project).sort(), ["pollen.yaml", "skills"]);

    await pollen(LOCAL, { global: true }, { env: { HOME: "/home" } });
    assert.equal(deployed("home/.claude/skills/hello"), skill("hello"));
  });

  it("validates without writing, and reports each invalid skill", async () => {
    write(join(project, "skills/hello/SKILL.md"), skill("other"));

    const { response } = await pollen(LOCAL, { command: "validate" });

    assert.equal(response.status, "validated", response.error);
    assert.deepEqual(response.skills, []);
    assert.equal(response.problems.length, 1);
    assert.equal(response.problems[0].kind, "skills");
    assert.deepEqual(readdirSync(project).sort(), ["pollen.yaml", "skills"]);
  });
});
