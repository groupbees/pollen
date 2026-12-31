use std::path::Path;

use pollen_core::well_known::{MAX_ARTIFACT_BYTES, MAX_INDEX_BYTES, SCHEMA};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::*;

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const OTHER: &str = "89abcdef0123456789abcdef0123456789abcdef";
const INDEX: &str = "https://skills.example/.well-known/agent-skills/index.json";

fn skill(name: &str) -> String {
    format!("---\nname: {name}\ndescription: Does {name}.\n---\n")
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A project whose config is `config`, and a run of it deploying into
/// `out`, with `extra` added to the request.
fn answered(project: &Path, config: &str, extra: &Value) -> Response {
    write(&project.join("pollen.yaml"), config);
    let mut request = json!({
        "command": "update",
        "config": project.join("pollen.yaml"),
        "targets": [project.join("out")],
    });
    request
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    answer(&request.to_string(), &UserDirs::default())
}

fn error(response: Response) -> String {
    match response {
        Response::Failed { error } => error,
        other => panic!("expected a failure, got {other:?}"),
    }
}

fn git(revision: &str) -> String {
    format!(
        "version: 2\nrepos:\n  - repo: https://git.example/a\n    revision: {revision}\n    skills:\n      - path: skills\n"
    )
}

const WELL_KNOWN: &str = "version: 2\ndiscovery:\n  - url: https://skills.example\n";

/// An index listing `hello` at `/files/hello.md`, with the digest of `body`.
fn index(body: &str) -> String {
    json!({
        "$schema": SCHEMA,
        "skills": [{
            "name": "hello",
            "type": "skill-md",
            "url": "/files/hello.md",
            "digest": format!("sha256:{}", hex::encode(Sha256::digest(body))),
        }],
    })
    .to_string()
}

#[test]
fn asks_for_every_git_source_once_and_writes_nothing() {
    let project = tempfile::tempdir().unwrap();
    let config = format!(
        "{}  - repo: https://git.example/a\n    revision: v1.0.0\n    skills:\n      - path: more\n  - repo: https://git.example/b\n    revision: {COMMIT}  # v2.0.0\n    skills:\n      - path: skills\n",
        git("v1.0.0")
    );

    let response = answered(project.path(), &config, &json!({}));

    assert_eq!(
        response,
        Response::Missing {
            sources: vec![
                Needed::Git {
                    url: "https://git.example/a".to_owned(),
                    revision: "v1.0.0".to_owned(),
                    release: None,
                },
                Needed::Git {
                    url: "https://git.example/b".to_owned(),
                    revision: COMMIT.to_owned(),
                    release: Some("v2.0.0".to_owned()),
                },
            ]
        }
    );
    assert!(!project.path().join("out").exists());
}

#[test]
fn refuses_a_checkout_of_another_commit_than_the_pinned_one() {
    let project = tempfile::tempdir().unwrap();
    write(
        &project.path().join("a/skills/hello/SKILL.md"),
        &skill("hello"),
    );
    let checkout = |revision: &str, commit: &str| {
        let sources = json!({"git": [{
            "url": "https://git.example/a",
            "revision": revision,
            "root": project.path().join("a"),
            "commit": commit,
        }]});
        answered(
            project.path(),
            &git(revision),
            &json!({"sources": sources, "dryRun": true}),
        )
    };

    assert!(error(checkout(COMMIT, OTHER)).contains(&format!("instead of {COMMIT}")));
    assert!(error(checkout("v1.0.0", "v1.0.0")).contains("not a full commit id"));
    assert!(matches!(checkout(COMMIT, COMMIT), Response::Updated { .. }));
}

#[test]
fn asks_for_an_index_then_for_the_artifacts_it_selects() {
    let project = tempfile::tempdir().unwrap();
    let served = project.path().join("index.json");
    write(&served, &index("body"));
    let needed = |url: &str, max_bytes| Response::Missing {
        sources: vec![Needed::Download {
            url: url.to_owned(),
            max_bytes,
        }],
    };

    let first = answered(project.path(), WELL_KNOWN, &json!({}));
    // Relative links resolve against where the redirects led.
    let second = answered(
        project.path(),
        WELL_KNOWN,
        &json!({"sources": {"downloads": [{
            "url": INDEX, "path": served, "finalUrl": "https://cdn.example/index.json",
        }]}}),
    );

    assert_eq!(first, needed(INDEX, MAX_INDEX_BYTES));
    assert_eq!(
        second,
        needed("https://cdn.example/files/hello.md", MAX_ARTIFACT_BYTES)
    );
}

#[test]
fn refuses_an_artifact_the_index_does_not_vouch_for() {
    let project = tempfile::tempdir().unwrap();
    let work = project.path().join("work");
    write(&work.join("index.json"), &index(&skill("hello")));
    write(&work.join("hello.md"), "tampered");

    let response = answered(
        project.path(),
        WELL_KNOWN,
        &json!({
            "unpackDir": work,
            "sources": {"downloads": [
                {"url": INDEX, "path": work.join("index.json")},
                {"url": "https://skills.example/files/hello.md", "path": work.join("hello.md")},
            ]},
        }),
    );

    let error = error(response);
    assert!(error.contains("does not match its digest"), "{error}");
    assert!(!project.path().join("out").exists());
    // Only the two downloads are left: what was unpacked is gone.
    assert_eq!(std::fs::read_dir(&work).unwrap().count(), 2);
}

#[test]
fn refuses_a_home_directory_the_host_does_not_name() {
    let project = tempfile::tempdir().unwrap();
    write(
        &project.path().join("skills/hello/SKILL.md"),
        &skill("hello"),
    );
    let local = "version: 2\nrepos:\n  - repo: local\n    skills:\n      - path: skills\n";
    let to_home = format!("{local}        targets:\n          - ~/x\n");

    for (config, extra) in [
        (local, json!({"targets": ["~/x"]})),
        (local, json!({"targets": [], "global": true})),
        (to_home.as_str(), json!({"targets": []})),
    ] {
        let error = error(answered(project.path(), config, &extra));
        assert!(error.contains("set HOME"), "{error}");
    }
    assert!(!Path::new("~").exists());
}

#[test]
fn refuses_a_request_field_it_does_not_know() {
    let project = tempfile::tempdir().unwrap();

    let error = error(answered(
        project.path(),
        WELL_KNOWN,
        &json!({"dryrun": true}),
    ));

    assert!(error.contains("unknown field `dryrun`"), "{error}");
}
