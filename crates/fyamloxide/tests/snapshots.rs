// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! Snapshots, reviewed as files: messages with their places, what is written,
//! and the trees of documents.

use std::fmt::Write as _;

use fyamloxide::{CollectionStyle, Content, Document, EmitOptions, Node, ParseOptions, Style};

const DOCUMENT: &str = "\
# A service.
%TAG !e! tag:example.com,2000:
---
name: api   # its name
defaults: &defaults
  retries: 3
  timeout: 1.5
servers:
  # The first.
  - <<: *defaults
    host: a.example
  - !e!proxy {host: b.example, ports: [80, 443]}
script: |
  set -e
  run
note: >-
  folded
  text
quoted: \"tab\\there\"
single: 'it''s'
empty:
? [a, b]
: c
";

/// One line a node: its place, style, tag, anchor, value and comments.
fn tree(node: &Node, depth: usize, out: &mut String) {
    let at = node
        .span()
        .map(|span| {
            let (start, end) = (span.start, span.end);
            format!(
                "{}:{}-{}:{}",
                start.line, start.column, end.line, end.column
            )
        })
        .unwrap_or_default();
    let kind = match node.content() {
        Content::Scalar(text) => format!("{text:?}"),
        Content::Sequence(_) => "sequence".to_owned(),
        Content::Mapping(_) => "mapping".to_owned(),
        Content::Alias(name) => format!("*{name}"),
    };
    let style = match node.style() {
        Style::Plain => String::new(),
        other => format!(" {other:?}"),
    };
    write!(out, "{:indent$}{kind}{style} @{at}", "", indent = depth * 2).unwrap();
    if let Some(tag) = node.tag() {
        write!(out, " <{tag}>").unwrap();
    }
    if let Some(anchor) = node.anchor() {
        write!(out, " &{anchor}").unwrap();
    }
    let comments = node.comments();
    for (place, comment) in [
        ("top", &comments.top),
        ("right", &comments.right),
        ("bottom", &comments.bottom),
    ] {
        if let Some(comment) = comment {
            write!(out, " {place}={comment:?}").unwrap();
        }
    }
    out.push('\n');
    match node.content() {
        Content::Sequence(items) => items.iter().for_each(|item| tree(item, depth + 1, out)),
        Content::Mapping(entries) => {
            for (key, value) in entries {
                tree(key, depth + 1, out);
                tree(value, depth + 2, out);
            }
        }
        _ => {}
    }
}

fn parsed() -> Document {
    ParseOptions::new()
        .merge_keys(true)
        .name("service.yaml")
        .parse(DOCUMENT)
        .unwrap()
}

#[test]
fn the_tree_of_a_document() {
    let mut out = String::new();
    tree(parsed().root(), 0, &mut out);
    insta::assert_snapshot!(out);
}

#[test]
fn a_document_written_again() {
    insta::assert_snapshot!("preserved", parsed().to_yaml().unwrap());
    let block = EmitOptions::new().style(CollectionStyle::Block).indent(4);
    insta::assert_snapshot!("block", parsed().to_yaml_with(&block).unwrap());
    let flow = EmitOptions::new()
        .style(CollectionStyle::Flow)
        .comments(false);
    insta::assert_snapshot!("flow", parsed().to_yaml_with(&flow).unwrap());
}

#[test]
fn a_document_as_json() {
    let mut document = parsed().resolved().unwrap();
    let servers = document.root_mut().get_mut("servers").unwrap();
    servers.get_mut(1).unwrap().set_tag(None);
    let entries = document.root_mut().as_mapping_mut().unwrap();
    entries.retain(|(key, _)| key.as_str().is_some());
    insta::assert_snapshot!(document.to_json_pretty().unwrap());
}

#[test]
fn messages_with_their_places() {
    let inputs = [
        "a: [1, 2\n",
        "a: 'x\n",
        "a: 1\n b: 2\n",
        "\tkey: 1\n",
        "a: \"\\q\"\n",
        "a: 1\na: 2\n",
        "a: *none\n",
        "a: &x [*x]\n",
        "!!int x\n",
        "- !!map []\n",
        "%YAML 9.9\n--- a\n",
        "a\n---\nb\n",
        "? - a\n: 1\nb: !u!x y\n",
    ];
    let mut out = String::new();
    for input in inputs {
        let error = ParseOptions::new()
            .name("in.yaml")
            .parse(input)
            .unwrap_err();
        writeln!(out, "{input:?}\n  {:?}: {error}", error.kind()).unwrap();
    }
    insta::assert_snapshot!(out);
}
