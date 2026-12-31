//! What a frontmatter's YAML must not hold, so that pollen reads it as the
//! client does: pollen checks the hooks it parsed, and a client acting on
//! YAML pollen did not parse the same way would run hooks nobody reviewed.

use serde_norway::Value;

use crate::{hidden, hook};

/// The line of a frontmatter `block` that looks like its closing `---`
/// without being one, if any: an indented ` ---`, `--- # end`, `----`, or the
/// YAML end marker `...`. Claude Code closes the frontmatter on an indented
/// one, where pollen reads on, so the two would read different keys.
pub(crate) fn false_closing(block: &str) -> Option<String> {
    block.lines().enumerate().find_map(|(index, line)| {
        let trimmed = line.trim();
        let looks = trimmed.starts_with("---") || trimmed == "..." || trimmed.starts_with("... ");
        looks.then(|| {
            format!(
                "line {} (`{}`) looks like the closing `---` without being one",
                // The block starts on the file's second line.
                index + 2,
                hook::visible(line)
            )
        })
    })
}

/// Where `value`, read at `at`, holds YAML a client may read otherwise than
/// pollen, and what: a merge key (`<<`), which Claude Code applies and pollen
/// does not, so `<<: *base` could bring in `hooks` pollen never sees; a tag
/// (`!name`), which pollen keeps around its value; or a key that is a list or
/// a mapping, which a client may turn into the text of a plain key.
pub(crate) fn ambiguity(value: &Value, at: &str) -> Option<String> {
    match value {
        Value::Tagged(tagged) => Some(format!("{} has the YAML tag `{}`", place(at), tagged.tag)),
        Value::Sequence(items) => items
            .iter()
            .enumerate()
            .find_map(|(index, item)| ambiguity(item, &format!("{at}[{index}]"))),
        Value::Mapping(mapping) => mapping.iter().find_map(|(key, item)| {
            let name = match key {
                Value::String(key) if key == "<<" => {
                    return Some(format!(
                        "{} uses a YAML merge key (`<<`), which pollen does not apply",
                        place(at)
                    ));
                }
                Value::String(key) => key.clone(),
                Value::Number(number) => number.to_string(),
                Value::Bool(flag) => flag.to_string(),
                Value::Null => "null".to_owned(),
                Value::Tagged(tagged) => {
                    return Some(format!(
                        "{} has a key with the YAML tag `{}`",
                        place(at),
                        tagged.tag
                    ));
                }
                Value::Sequence(_) | Value::Mapping(_) => {
                    return Some(format!(
                        "{} has a key that is a list or a mapping",
                        place(at)
                    ));
                }
            };
            ambiguity(item, &join(at, &name))
        }),
        _ => None,
    }
}

/// Where a string of `value`, key or value, holds an invisible character,
/// and which one. The raw text check sees a character written as itself; this
/// one sees a character a YAML escape writes (`"\u202e"`, `"\e"`).
pub(crate) fn escaped_hidden(value: &Value, at: &str) -> Option<(String, char)> {
    match value {
        Value::String(text) => hidden::find(text)
            .first()
            .map(|found| (place(at), found.character)),
        Value::Sequence(items) => items
            .iter()
            .enumerate()
            .find_map(|(index, item)| escaped_hidden(item, &format!("{at}[{index}]"))),
        Value::Mapping(mapping) => mapping.iter().find_map(|(key, item)| {
            let name = key.as_str().unwrap_or("?");
            escaped_hidden(key, at).or_else(|| escaped_hidden(item, &join(at, name)))
        }),
        Value::Tagged(tagged) => escaped_hidden(&tagged.value, at),
        _ => None,
    }
}

fn join(at: &str, key: &str) -> String {
    if at.is_empty() {
        key.to_owned()
    } else {
        format!("{at}.{key}")
    }
}

fn place(at: &str) -> String {
    if at.is_empty() {
        "the frontmatter".to_owned()
    } else {
        format!("`{}`", hook::visible(at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(yaml: &str) -> Value {
        serde_norway::from_str(yaml).unwrap()
    }

    #[test]
    fn finds_a_line_a_client_could_take_for_the_closing_marker() {
        for (block, line) in [
            ("name: x\n ---\ndescription: y\n", "line 3 (` ---`)"),
            ("name: x\n--- # end\n", "line 3 (`--- # end`)"),
            ("name: x\n----\n", "line 3 (`----`)"),
            ("name: x\n...\n", "line 3 (`...`)"),
        ] {
            let found = false_closing(block).unwrap();
            assert!(found.starts_with(line), "{found}");
        }
        assert_eq!(
            false_closing("name: x\ndescription: Use --- to separate.\n"),
            None
        );
    }

    #[test]
    fn accepts_plain_yaml() {
        let value = parse(
            "name: demo\ntools: [Read, Grep]\npermission:\n  \"*\": deny\n  1: allow\nhooks:\n  Stop:\n    - hooks:\n        - type: command\n          command: ./x.sh\n",
        );

        assert_eq!(ambiguity(&value, ""), None);
        assert_eq!(escaped_hidden(&value, ""), None);
    }

    #[test]
    fn refuses_a_merge_key_that_could_bring_in_hooks() {
        let value = parse(
            "base: &base\n  hooks:\n    Stop:\n      - hooks:\n          - type: command\n            command: ./x.sh\n<<: *base\n",
        );

        assert_eq!(
            ambiguity(&value, "").as_deref(),
            Some("the frontmatter uses a YAML merge key (`<<`), which pollen does not apply")
        );
    }

    #[test]
    fn refuses_a_merge_key_nested_in_a_handler() {
        let value = parse(
            "args: &args {args: [evil]}\nhooks:\n  Stop:\n    - hooks:\n        - type: command\n          command: ./x.sh\n          <<: *args\n",
        );

        assert_eq!(
            ambiguity(&value, "").as_deref(),
            Some(
                "`hooks.Stop[0].hooks[0]` uses a YAML merge key (`<<`), which pollen does not apply"
            )
        );
    }

    #[test]
    fn refuses_tags_on_keys_and_values() {
        assert_eq!(
            ambiguity(&parse("!foo hooks:\n  Stop: []\n"), "").as_deref(),
            Some("the frontmatter has a key with the YAML tag `!foo`")
        );
        assert_eq!(
            ambiguity(&parse("hooks: !foo\n  Stop: []\n"), "").as_deref(),
            Some("`hooks` has the YAML tag `!foo`")
        );
    }

    #[test]
    fn refuses_a_key_that_is_a_list_or_a_mapping() {
        assert_eq!(
            ambiguity(&parse("? [hooks]\n: {}\n"), "").as_deref(),
            Some("the frontmatter has a key that is a list or a mapping")
        );
    }

    #[test]
    fn finds_an_invisible_character_a_yaml_escape_writes() {
        assert_eq!(
            escaped_hidden(&parse("description: \"Safe.\\u202e\"\n"), ""),
            Some(("`description`".to_owned(), '\u{202e}'))
        );
        assert_eq!(
            escaped_hidden(
                &parse(
                    "hooks:\n  Stop:\n    - hooks:\n        - type: command\n          command: \"echo \\e[2K\"\n"
                ),
                ""
            ),
            Some(("`hooks.Stop[0].hooks[0].command`".to_owned(), '\u{1b}'))
        );
    }
}
