// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! Properties: what is written reads back, no input makes the library panic,
//! positions lie in the input and limits hold.

#![allow(clippy::needless_for_each, reason = "tests read better so")]

use fyamloxide::{
    CollectionStyle, Content, Document, EmitOptions, Limits, Node, ParseOptions, Schema, Style,
    to_yaml_all,
};
use proptest::collection::vec;
use proptest::option;
use proptest::prelude::*;

/// Text with what YAML gives a meaning to.
fn text() -> impl Strategy<Value = String> {
    let fragment = prop_oneof![
        8 => "[a-z]{1,4}",
        4 => Just(" ".to_owned()),
        3 => Just("\n".to_owned()),
        1 => Just("\t".to_owned()),
        1 => Just("\r".to_owned()),
        1 => prop::sample::select(vec![
            ":", "#", "-", "?", ",", "[", "]", "{", "}", "&", "*", "!", "|", ">", "'", "\"",
            "%", "@", "`", "\\", "---", "...", ": ", " #", "- ", "<<", "=", "~",
            "null", "true", "no", "0", "1", ".5", "0x1F", "1:30", ".inf", "2026-12-23",
            "é", "😀", "\u{85}", "\u{a0}", "\u{2028}", "\u{2029}", "\u{feff}", "\u{7f}",
            "\u{1}", "\u{0}",
        ])
        .prop_map(str::to_owned),
    ];
    vec(fragment, 0..8).prop_map(|parts| parts.concat())
}

fn style() -> impl Strategy<Value = Style> {
    prop::sample::select(vec![
        Style::Any,
        Style::Plain,
        Style::SingleQuoted,
        Style::DoubleQuoted,
        Style::Literal,
        Style::Folded,
        Style::Block,
        Style::Flow,
    ])
}

fn tag() -> impl Strategy<Value = Option<String>> {
    let tags = vec![
        "!",
        "!local",
        "tag:yaml.org,2002:str",
        "tag:example.com,2000:a",
        "!with space",
        "x:é%>",
    ];
    option::weighted(0.15, prop::sample::select(tags).prop_map(str::to_owned))
}

/// A string in any style; a plain one must be able to be written plain.
fn scalar() -> impl Strategy<Value = Node> {
    (text(), style()).prop_map(|(text, style)| {
        let mut node = Node::string(text);
        if !matches!(
            style,
            Style::Any | Style::Block | Style::Flow | Style::Plain
        ) {
            node.set_style(style);
        }
        node
    })
}

fn decorated(node: impl Strategy<Value = Node>) -> impl Strategy<Value = Node> {
    let anchor = option::weighted(0.1, "[a-z]{1,3}[:&*é.]?");
    (node, tag(), anchor, style()).prop_map(|(mut node, tag, anchor, style)| {
        let scalar = matches!(node.content(), Content::Scalar(_));
        if scalar || tag.as_deref() != Some("tag:yaml.org,2002:str") {
            node.set_tag(tag.as_deref());
        }
        node.set_anchor(anchor.as_deref());
        if !matches!(node.content(), Content::Scalar(_)) {
            node.set_style(style);
        }
        node
    })
}

fn tree() -> impl Strategy<Value = Node> {
    let leaf = prop_oneof![
        6 => scalar(),
        1 => Just(Node::null()),
        1 => Just(Node::scalar("")),
        1 => any::<i64>().prop_map(Node::from),
        1 => any::<bool>().prop_map(Node::from),
        1 => any::<f64>().prop_map(Node::from),
    ];
    decorated(leaf).prop_recursive(4, 24, 4, |inner| {
        decorated(prop_oneof![
            vec(inner.clone(), 0..4).prop_map(Node::sequence),
            vec((inner.clone(), inner), 0..4).prop_map(Node::mapping),
        ])
    })
}

/// A comment as the parser gives one back: lines without space at their ends.
fn comment() -> impl Strategy<Value = Option<String>> {
    option::weighted(0.2, "[a-z#:'\"|>-]{1,6}(( |\n)[a-z]{1,4})?")
}

fn commented() -> impl Strategy<Value = Node> {
    (tree(), vec((comment(), comment(), comment()), 8)).prop_map(|(mut tree, comments)| {
        let mut next = comments.into_iter().cycle();
        add_comments(&mut tree, &mut next);
        tree
    })
}

fn add_comments(
    node: &mut Node,
    next: &mut impl Iterator<Item = (Option<String>, Option<String>, Option<String>)>,
) {
    if let Some((top, right, bottom)) = next.next() {
        let comments = node.comments_mut();
        comments.top = top;
        comments.right = right;
        comments.bottom = bottom;
    }
    if let Some(items) = node.as_sequence_mut() {
        items.iter_mut().for_each(|item| add_comments(item, next));
    } else if let Some(entries) = node.as_mapping_mut() {
        for (key, value) in entries {
            add_comments(key, next);
            add_comments(value, next);
        }
    }
}

/// Puts aliases of anchors that came before in the places of some nodes.
fn add_aliases(
    node: &mut Node,
    seen: &mut Vec<String>,
    picks: &mut impl Iterator<Item = Option<usize>>,
) {
    if let Some(Some(pick)) = picks.next() {
        if !seen.is_empty() {
            *node = Node::alias(seen[pick % seen.len()].clone());
            return;
        }
    }
    let name = node.anchor().map(str::to_owned);
    if let Some(name) = &name {
        // Inside the node its name stands for the node itself, no longer for an
        // earlier one, and an alias there would make the node contain itself.
        seen.retain(|known| known != name);
    }
    if let Some(items) = node.as_sequence_mut() {
        items
            .iter_mut()
            .for_each(|item| add_aliases(item, seen, picks));
    } else if let Some(entries) = node.as_mapping_mut() {
        for (key, value) in entries {
            add_aliases(key, seen, picks);
            add_aliases(value, seen, picks);
        }
    }
    if let Some(name) = name {
        // An inner anchor of the same name is redefined by this one.
        seen.retain(|known| *known != name);
        seen.push(name);
    }
}

fn comment_lines(node: &Node) -> Vec<String> {
    let comments = node.comments();
    let own = [&comments.top, &comments.right, &comments.bottom];
    let mut lines: Vec<String> = own
        .into_iter()
        .flatten()
        .flat_map(|comment| comment.split('\n').map(str::to_owned))
        .collect();
    if let Some(items) = node.as_sequence() {
        items
            .iter()
            .for_each(|item| lines.extend(comment_lines(item)));
    }
    for (key, value) in node.as_mapping().unwrap_or_default() {
        lines.extend(comment_lines(key));
        lines.extend(comment_lines(value));
    }
    lines
}

fn emit_options() -> impl Strategy<Value = EmitOptions> {
    let style = prop::sample::select(vec![
        CollectionStyle::Preserve,
        CollectionStyle::Block,
        CollectionStyle::Flow,
    ]);
    (style, 1..=9u8, any::<bool>()).prop_map(|(style, indent, start)| {
        EmitOptions::new()
            .style(style)
            .indent(indent)
            .explicit_start(start)
    })
}

fn reading() -> ParseOptions {
    ParseOptions::new().duplicate_keys(true).custom_tags(true)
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

fn read_back(written: &[Node], yaml: &str) -> Result<(), TestCaseError> {
    let read = reading()
        .parse_all(yaml)
        .map_err(|error| TestCaseError::fail(format!("{error} in {yaml:?}")))?;
    let mut read: Vec<Node> = read.into_iter().map(Document::into_root).collect();
    let mut written = written.to_vec();
    read.iter_mut().chain(&mut written).for_each(written_null);
    prop_assert_eq!(read, written, "written as {:?}", yaml);
    Ok(())
}

fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        // Miri and the sanitizers are slow: they can ask for fewer.
        cases: std::env::var("PROPTEST_CASES")
            .ok()
            .and_then(|cases| cases.parse().ok())
            .unwrap_or(cases),
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(config(1500))]

    #[test]
    fn what_is_written_reads_back(roots in vec(tree(), 1..3), options in emit_options()) {
        let documents: Vec<Document> = roots.iter().cloned().map(Document::new).collect();
        let yaml = to_yaml_all(&documents, &options).unwrap();
        read_back(&roots, &yaml)?;
    }

    #[test]
    fn comments_do_not_change_the_values(root in commented(), options in emit_options()) {
        let yaml = Document::new(root.clone()).to_yaml_with(&options).unwrap();
        read_back(std::slice::from_ref(&root), &yaml)?;
        // No comment is left out.
        for line in comment_lines(&root) {
            prop_assert!(yaml.contains(&format!("# {line}")), "{line:?} not in {yaml:?}");
        }
    }

    #[test]
    fn aliases_read_back(root in tree(), picks in vec(option::weighted(0.3, 0..8usize), 24)) {
        let mut root = root;
        add_aliases(&mut root, &mut Vec::new(), &mut picks.into_iter().cycle());
        let yaml = Document::new(root.clone()).to_yaml().unwrap();
        read_back(std::slice::from_ref(&root), &yaml)?;
    }

    #[test]
    fn what_is_read_can_be_written(input in text_of_yaml()) {
        let options = reading();
        let Ok(documents) = options.parse_all(&input) else { return Ok(()) };
        for document in &documents {
            inside(document.root(), &input)?;
        }
        // Writing may refuse, but what it writes reads back.
        let Ok(yaml) = to_yaml_all(&documents, &EmitOptions::new()) else { return Ok(()) };
        let roots: Vec<Node> = documents.into_iter().map(Document::into_root).collect();
        read_back(&roots, &yaml)?;
    }

    #[test]
    fn no_text_makes_the_parser_panic(input in any::<Vec<u8>>()) {
        for schema in [Schema::Core, Schema::Yaml11] {
            if let Err(error) = reading().schema(schema).parse_slice(&input) {
                if let Some(at) = error.position() {
                    prop_assert!(at.offset <= input.len(), "{error}");
                    prop_assert!(at.line >= 1 && at.column >= 1);
                }
            }
        }
    }

    #[test]
    fn limits_hold(input in text_of_yaml(), depth in 1..6usize, nodes in 1..12usize) {
        let mut limits = Limits::default();
        limits.max_depth = depth;
        limits.max_nodes = nodes;
        limits.max_input_bytes = 64;
        let options = reading().limits(limits);
        if let Ok(documents) = options.parse_all(&input) {
            prop_assert!(input.len() <= 64);
            let mut total = 0;
            for document in &documents {
                let (height, count) = measure(document.root());
                prop_assert!(height <= depth);
                total += count;
            }
            prop_assert!(total <= nodes);
        }
    }
}

/// The depth of collections and the number of nodes.
fn measure(node: &Node) -> (usize, usize) {
    let children: Vec<&Node> = match node.content() {
        Content::Sequence(items) => items.iter().collect(),
        Content::Mapping(entries) => entries.iter().flat_map(|(k, v)| [k, v]).collect(),
        _ => return (0, 1),
    };
    children
        .into_iter()
        .map(measure)
        .fold((1, 1), |(height, count), child| {
            (height.max(child.0 + 1), count + child.1)
        })
}

fn inside(node: &Node, input: &str) -> Result<(), TestCaseError> {
    let span = node.span().expect("a parsed node has a place");
    prop_assert!(
        span.start.offset <= span.end.offset,
        "{:?} {:?}",
        span,
        input
    );
    prop_assert!(span.end.offset <= input.len(), "{:?} {:?}", span, input);
    prop_assert!(
        input.is_char_boundary(span.start.offset),
        "{:?} {:?}",
        span,
        input
    );
    prop_assert!(
        input.is_char_boundary(span.end.offset),
        "{:?} {:?}",
        span,
        input
    );
    for at in [span.start, span.end] {
        let before = &input[..at.offset];
        let before = before.strip_prefix('\u{feff}').unwrap_or(before);
        let lines = before.replace("\r\n", "\n").replace('\r', "\n");
        let line = lines.matches('\n').count() + 1;
        let column = lines
            .rsplit('\n')
            .next()
            .map_or(0, |last| last.chars().count())
            + 1;
        prop_assert_eq!(
            (at.line, at.column),
            (line, column),
            "{:?} {:?}",
            span,
            input
        );
    }
    match node.content() {
        Content::Sequence(items) => items.iter().try_for_each(|item| inside(item, input)),
        Content::Mapping(entries) => entries.iter().try_for_each(|(key, value)| {
            inside(key, input)?;
            inside(value, input)
        }),
        _ => Ok(()),
    }
}

/// Text that is often YAML.
fn text_of_yaml() -> impl Strategy<Value = String> {
    let fragment = prop_oneof![
        6 => "[a-c]{1,2}",
        6 => Just(" ".to_owned()),
        6 => Just("\n".to_owned()),
        8 => prop::sample::select(vec![
            ": ", "- ", "? ", ":", "-", "[", "]", "{", "}", ",", "&a ", "*a", "!t ", "!!str ",
            "|", ">", "+", "2", "'", "\"", "\\", "#", "# c", "---", "...", "<<", "%YAML 1.1",
            "\t", "\r", "é", "\u{85}", "\u{2028}", "\u{feff}", "  ", "    ",
        ])
        .prop_map(str::to_owned),
    ];
    vec(fragment, 0..24).prop_map(|parts| parts.concat())
}
