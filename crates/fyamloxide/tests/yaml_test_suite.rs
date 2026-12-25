// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! The YAML Test Suite: every case is parsed, compared with its events and its
//! JSON, written and read back. The cases where libfyaml or this library does
//! otherwise are listed with their reason, and the list must be exact.

#![allow(
    clippy::needless_for_each,
    clippy::zero_sized_map_values,
    reason = "tests read better so"
)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use fyamloxide::{
    CollectionStyle, Content, Document, EmitOptions, Node, ParseOptions, Style, to_yaml_all,
};

/// What differs from the suite, by case and check.
const EXPECTED: &[(&str, &str)] = &[
    // YAML 1.2 says to warn about a directive that is not known and go on;
    // libfyaml refuses it.
    ("2LFX", "refused"),
    ("6LVF", "refused"),
    ("MUS6/05", "refused"),
    ("MUS6/06", "refused"),
];

fn cases() -> Vec<(String, PathBuf)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/yaml-test-suite/data");
    let mut cases = Vec::new();
    let mut pending = vec![root.clone()];
    while let Some(directory) = pending.pop() {
        if directory.join("in.yaml").is_file() {
            let name = directory.strip_prefix(&root).unwrap();
            cases.push((name.to_str().unwrap().replace('\\', "/"), directory));
            continue;
        }
        for entry in fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            }
        }
    }
    cases.sort();
    cases
}

fn options() -> ParseOptions {
    ParseOptions::new().duplicate_keys(true).custom_tags(true)
}

fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
        .replace('\r', "\\r")
        .replace('\u{8}', "\\b")
}

/// The events of a node, as `test.event` writes them.
fn events(node: &Node, out: &mut String) {
    let mut properties = String::new();
    if let Some(anchor) = node.anchor() {
        write!(properties, " &{anchor}").unwrap();
    }
    if let Some(tag) = node.tag() {
        write!(properties, " <{tag}>").unwrap();
    }
    let flow = node.style() == Style::Flow;
    match node.content() {
        Content::Scalar(text) => {
            let style = match node.style() {
                Style::SingleQuoted => '\'',
                Style::DoubleQuoted => '"',
                Style::Literal => '|',
                Style::Folded => '>',
                _ => ':',
            };
            writeln!(out, "=VAL{properties} {style}{}", escaped(text)).unwrap();
        }
        Content::Sequence(items) => {
            let mark = if flow { " []" } else { "" };
            writeln!(out, "+SEQ{mark}{properties}").unwrap();
            items.iter().for_each(|item| events(item, out));
            out.push_str("-SEQ\n");
        }
        Content::Mapping(entries) => {
            let mark = if flow { " {}" } else { "" };
            writeln!(out, "+MAP{mark}{properties}").unwrap();
            for (key, value) in entries {
                events(key, out);
                events(value, out);
            }
            out.push_str("-MAP\n");
        }
        Content::Alias(name) => writeln!(out, "=ALI *{name}").unwrap(),
    }
}

/// `test.event` without what a tree does not keep: how documents start and end.
fn expected_events(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let line = match line {
            "+STR" | "-STR" => continue,
            "+DOC ---" => "+DOC",
            "-DOC ..." => "-DOC",
            other => other,
        };
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn actual_events(documents: &[Document]) -> String {
    let mut out = String::new();
    for document in documents {
        out.push_str("+DOC\n");
        events(document.root(), &mut out);
        out.push_str("-DOC\n");
    }
    out
}

/// Numbers of the same value are the same, however they are written.
fn same_json(left: &serde_json::Value, right: &serde_json::Value) -> bool {
    use serde_json::Value;
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_json(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, a)| b.get(key).is_some_and(|b| same_json(a, b)))
        }
        _ => left == right,
    }
}

/// JSON has no tags: this library refuses those that are not of the core
/// schema, and the suite drops them.
fn without_own_tags(node: &mut Node) {
    let core = ["null", "bool", "int", "float", "str", "seq", "map"];
    let own = node.tag().is_some_and(|tag| {
        let core_tag = tag.strip_prefix("tag:yaml.org,2002:");
        tag != "!" && !core_tag.is_some_and(|name| core.contains(&name))
    });
    if own {
        node.set_tag(None);
    }
    if let Some(items) = node.as_sequence_mut() {
        items.iter_mut().for_each(without_own_tags);
    } else if let Some(entries) = node.as_mapping_mut() {
        for (key, value) in entries {
            without_own_tags(key);
            without_own_tags(value);
        }
    }
}

fn check_json(documents: &[Document], expected: &str) -> Result<(), String> {
    let expected: Vec<serde_json::Value> = serde_json::Deserializer::from_str(expected)
        .into_iter()
        .collect::<Result<_, _>>()
        .map_err(|error| format!("bad in.json: {error}"))?;
    if expected.len() != documents.len() {
        return Err(format!(
            "{} documents, not {}",
            documents.len(),
            expected.len()
        ));
    }
    for (document, expected) in documents.iter().zip(expected) {
        let mut document = document.clone();
        without_own_tags(document.root_mut());
        let json = document.to_json().map_err(|error| error.to_string())?;
        let actual: serde_json::Value =
            serde_json::from_str(&json).map_err(|error| format!("{error}: {json}"))?;
        if !same_json(&actual, &expected) {
            return Err(format!("{actual} is not {expected}"));
        }
    }
    Ok(())
}

/// An empty plain scalar in a sequence is written out, as `null` or `""`.
fn written_null(node: &mut Node) {
    let empty = node.text() == Some("");
    let tagged = node
        .tag()
        .is_some_and(|tag| tag != "tag:yaml.org,2002:null");
    if (empty && tagged) || node.is_null() {
        let anchor = node.anchor().map(str::to_owned);
        let tag = node.tag().map(str::to_owned);
        if empty && tagged {
            *node = Node::scalar("");
            node.set_style(Style::DoubleQuoted);
        } else {
            *node = Node::null();
        }
        node.set_anchor(anchor.as_deref());
        node.set_tag(tag.as_deref());
    } else if let Some(items) = node.as_sequence_mut() {
        items.iter_mut().for_each(written_null);
    } else if let Some(entries) = node.as_mapping_mut() {
        for (key, value) in entries {
            written_null(key);
            written_null(value);
        }
    }
}

fn check_round_trip(documents: &[Document], emit: &EmitOptions) -> Result<(), String> {
    let yaml = to_yaml_all(documents, emit).map_err(|error| format!("emit: {error}"))?;
    let mut read = options()
        .parse_all(&yaml)
        .map_err(|error| format!("reparse: {error} in {yaml:?}"))?;
    let mut documents: Vec<Document> = documents.to_vec();
    for document in read.iter_mut().chain(&mut documents) {
        written_null(document.root_mut());
    }
    if read != documents {
        return Err(format!("reads back otherwise: {yaml:?}"));
    }
    Ok(())
}

fn run(directory: &Path, failures: &mut Vec<(&'static str, String)>) {
    let input = fs::read(directory.join("in.yaml")).unwrap();
    let parsed = std::str::from_utf8(&input)
        .map_err(|error| error.to_string())
        .and_then(|text| options().parse_all(text).map_err(|error| error.to_string()));
    if directory.join("error").is_file() {
        if parsed.is_ok() {
            failures.push(("accepted", "parses, but is an error".into()));
        }
        return;
    }
    let documents = match parsed {
        Ok(documents) => documents,
        Err(error) => {
            failures.push(("refused", error));
            return;
        }
    };
    let expected = expected_events(&fs::read_to_string(directory.join("test.event")).unwrap());
    let actual = actual_events(&documents);
    if actual != expected {
        failures.push(("events", format!("\n{actual}is not\n{expected}")));
    }
    if let Ok(json) = fs::read_to_string(directory.join("in.json")) {
        if let Err(error) = check_json(&documents, &json) {
            failures.push(("json", error));
        }
    }
    let ways = [
        ("round trip", EmitOptions::new()),
        ("block", EmitOptions::new().style(CollectionStyle::Block)),
        ("flow", EmitOptions::new().style(CollectionStyle::Flow)),
        ("no comments", EmitOptions::new().comments(false)),
    ];
    for (name, emit) in ways {
        if let Err(error) = check_round_trip(&documents, &emit) {
            failures.push((name, error));
        }
    }
}

#[test]
fn the_suite_passes_but_for_the_listed_cases() {
    let cases = cases();
    assert_eq!(cases.len(), 402);
    let expected: BTreeMap<(&str, &str), ()> = EXPECTED.iter().map(|&case| (case, ())).collect();
    let mut seen = BTreeMap::new();
    let mut unexpected = String::new();
    for (name, directory) in &cases {
        let mut failures = Vec::new();
        run(directory, &mut failures);
        for (check, detail) in failures {
            seen.insert((name.clone(), check), ());
            if !expected.contains_key(&(name.as_str(), check)) {
                writeln!(unexpected, "{name} {check}: {detail}").unwrap();
            }
        }
    }
    for (name, check) in expected.keys() {
        if !seen.contains_key(&(name.to_string(), *check)) {
            writeln!(unexpected, "{name} {check}: listed, but passes").unwrap();
        }
    }
    assert!(unexpected.is_empty(), "{unexpected}");
}
