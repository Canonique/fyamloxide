// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! What each fuzz target does with its bytes. A panic, an abort or a report of
//! a sanitizer is a finding.

use std::collections::BTreeMap;

use fyamloxide::{
    CollectionStyle, Content, Document, EmitOptions, Limits, Node, ParseOptions, Schema, Style,
    to_yaml_all,
};
use serde::{Deserialize, Serialize};

/// The limits of the targets: small, so that a run is fast.
fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_input_bytes = 1 << 16;
    limits.max_nodes = 10_000;
    limits.max_alias_nodes = 10_000;
    limits.max_alias_bytes = 1 << 18;
    limits
}

/// Every way to read a text, then what is read from the result.
pub fn parse(data: &[u8]) {
    let strict = ParseOptions::new().limits(limits());
    let lenient = ParseOptions::new()
        .limits(limits())
        .schema(Schema::Yaml11)
        .duplicate_keys(true);
    for options in [strict, lenient] {
        let Ok(text) = std::str::from_utf8(data) else {
            assert!(options.parse_slice(data).is_err());
            continue;
        };
        for document in options.documents(text) {
            let Ok(document) = document else { break };
            document.validate().expect("what was parsed is valid");
            let _ = document.pointer("/a/0/b");
            if let Ok(resolved) = document.resolved() {
                let _ = resolved.to_json();
                let _ = resolved.to_json_pretty();
            }
        }
    }
}

/// An empty plain scalar in a sequence is written out, as `null` or `""`.
fn written_null(node: &mut Node) {
    if matches!(node.content(), Content::Scalar(text) if text.is_empty() || text == "null") {
        let empty = node.text() == Some("");
        let anchor = node.anchor().map(str::to_owned);
        let tag = node.tag().map(str::to_owned);
        if empty
            && tag
                .as_deref()
                .is_some_and(|tag| tag != "tag:yaml.org,2002:null")
        {
            *node = Node::scalar("");
            node.set_style(Style::DoubleQuoted);
        } else if node.is_null() {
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

fn reading() -> ParseOptions {
    ParseOptions::new().duplicate_keys(true)
}

fn emit_options(choice: u8) -> EmitOptions {
    let style = match choice % 3 {
        0 => CollectionStyle::Preserve,
        1 => CollectionStyle::Block,
        _ => CollectionStyle::Flow,
    };
    EmitOptions::new()
        .style(style)
        .indent(1 + (choice >> 2) % 9)
        .explicit_start(choice & 0x80 != 0)
}

/// What is written from `roots` reads back as the same values.
fn read_back(roots: &[Node], yaml: &str) {
    let read = reading()
        .parse_all(yaml)
        .unwrap_or_else(|error| panic!("{error} in {yaml:?}"));
    let mut read: Vec<Node> = read.into_iter().map(Document::into_root).collect();
    let mut written = roots.to_vec();
    read.iter_mut().chain(&mut written).for_each(written_null);
    assert_eq!(read, written, "written as {yaml:?}");
}

/// Reads a text, writes it and reads it again. The first byte chooses how.
pub fn roundtrip(data: &[u8]) {
    let Some((&choice, data)) = data.split_first() else {
        return;
    };
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(documents) = reading().limits(limits()).parse_all(text) else {
        return;
    };
    // Writing may refuse, but what it writes reads back.
    let Ok(yaml) = to_yaml_all(&documents, &emit_options(choice)) else {
        return;
    };
    let roots: Vec<Node> = documents.into_iter().map(Document::into_root).collect();
    read_back(&roots, &yaml);
}

/// Takes the bytes of a tree apart.
struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn next(&mut self) -> u8 {
        let Some((&first, rest)) = self.0.split_first() else {
            return 0;
        };
        self.0 = rest;
        first
    }

    fn text(&mut self) -> String {
        let length = usize::from(self.next() % 24).min(self.0.len());
        let (text, rest) = self.0.split_at(length);
        self.0 = rest;
        String::from_utf8_lossy(text).into_owned()
    }

    fn comment(&mut self) -> Option<String> {
        let text = self.text();
        let barred = |c: char| c.is_control() || matches!(c, '\u{feff}' | '\u{fffe}' | '\u{ffff}');
        let usable = !text.contains(barred) && text.trim() == text;
        (usable && !text.is_empty()).then_some(text)
    }

    fn node(&mut self, depth: usize) -> Node {
        let kind = self.next();
        let mut node = match kind % 8 {
            0 if depth < 6 => {
                let length = self.next() % 4;
                Node::sequence(
                    (0..length)
                        .map(|_| self.node(depth + 1))
                        .collect::<Vec<_>>(),
                )
            }
            1 if depth < 6 => {
                let length = self.next() % 4;
                let entries = (0..length).map(|_| (self.node(depth + 1), self.node(depth + 1)));
                Node::mapping(entries.collect::<Vec<_>>())
            }
            2 => Node::null(),
            3 => Node::scalar(""),
            _ => Node::string(self.text()),
        };
        let style = match (kind >> 3) % 8 {
            0 => Style::Any,
            1 => Style::Plain,
            2 => Style::SingleQuoted,
            3 => Style::DoubleQuoted,
            4 => Style::Literal,
            5 => Style::Folded,
            6 => Style::Block,
            _ => Style::Flow,
        };
        let is_scalar = matches!(node.content(), Content::Scalar(_));
        // A plain style would change what a string means.
        let plain = matches!(
            style,
            Style::Any | Style::Plain | Style::Block | Style::Flow
        );
        if !is_scalar || !plain {
            node.set_style(style);
        }
        let extra = self.next();
        if extra & 1 != 0 {
            let tags = ["!", "!a", "tag:example.com,2000:a", "!with space", "x:é%>"];
            node.set_tag(Some(tags[usize::from(extra >> 4) % tags.len()]));
        }
        if extra & 2 != 0 {
            let anchors = ["a", "b", "a:", "é", "x.y"];
            node.set_anchor(Some(anchors[usize::from(extra >> 4) % anchors.len()]));
        }
        if extra & 4 != 0 {
            let top = self.comment();
            node.comments_mut().top = top;
        }
        if extra & 8 != 0 {
            let right = self.comment();
            node.comments_mut().right = right;
        }
        node
    }
}

/// Builds a tree from the bytes, writes it and reads it again.
pub fn tree(data: &[u8]) {
    let Some((&choice, data)) = data.split_first() else {
        return;
    };
    let root = Bytes(data).node(0);
    let yaml = match Document::new(root.clone()).to_yaml_with(&emit_options(choice)) {
        Ok(yaml) => yaml,
        Err(error) => panic!("{error} for {root:?}"),
    };
    read_back(std::slice::from_ref(&root), &yaml);
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
enum Choice {
    Nothing,
    One(String),
    Two(u8, bool),
    Named { a: Option<i64>, b: Vec<f64> },
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Record {
    name: String,
    choices: Vec<Choice>,
    rest: BTreeMap<String, Option<i32>>,
}

/// serde from text, into a tree and into a type, and back.
pub fn serde(data: &[u8]) {
    let _ = fyamloxide::from_slice::<Node>(data);
    let _ = fyamloxide::from_slice::<BTreeMap<String, Vec<Option<String>>>>(data);
    let Ok(record) = fyamloxide::from_slice::<Record>(data) else {
        return;
    };
    let yaml = fyamloxide::to_string(&record).expect("a value that was read can be written");
    let again: Record =
        fyamloxide::from_str(&yaml).unwrap_or_else(|error| panic!("{error} in {yaml:?}"));
    // NaN is not equal to itself.
    assert_eq!(
        format!("{again:?}"),
        format!("{record:?}"),
        "written as {yaml:?}"
    );
}

#[cfg(test)]
mod tests {
    /// The seeds go through every target.
    #[test]
    fn the_seeds_pass() {
        let seeds = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../corpus/seeds");
        for seed in std::fs::read_dir(seeds).unwrap() {
            let data = std::fs::read(seed.unwrap().path()).unwrap();
            super::parse(&data);
            super::roundtrip(&data);
            super::tree(&data);
            super::serde(&data);
        }
    }
}
