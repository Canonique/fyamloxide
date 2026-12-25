// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! What the library does, through its public API.

#![allow(clippy::assert_is_empty, reason = "tests read better so")]

use std::fs;

use fyamloxide::{
    CollectionStyle, Content, Document, EmitOptions, ErrorKind, Limits, Node, ParseOptions,
    Position, Scalar, Schema, Style, parse_all, to_yaml_all,
};

fn kind_of(input: &str) -> ErrorKind {
    Document::parse(input).unwrap_err().kind()
}

#[test]
fn reads_a_document_into_a_tree() {
    let document =
        Document::parse("name: x\nports: [80, 0x1BB]\nratio: 0.5\non: true\nno: ~\n").unwrap();
    let root = document.root();
    assert_eq!(root.get("name").and_then(Node::as_str), Some("x"));
    assert_eq!(
        root.get("ports")
            .and_then(|p| p.get(1))
            .and_then(Node::as_i64),
        Some(443)
    );
    assert_eq!(root.get("ratio").and_then(Node::as_f64), Some(0.5));
    assert_eq!(root.get("on").and_then(Node::as_bool), Some(true));
    assert!(root.get("no").is_some_and(Node::is_null));
    assert_eq!(root.get("absent"), None);
    assert_eq!(root.get(0), None);
    assert_eq!(
        document.pointer("/ports/0").unwrap().and_then(Node::as_u64),
        Some(80)
    );
    assert_eq!(document.pointer("/ports/9").unwrap(), None);
    assert_eq!(document.schema(), Schema::Core);
    assert_eq!(document.name(), None);
}

#[test]
fn places_nodes_and_errors() {
    let document = Document::parse("a:\n  é: [x, yz]\n").unwrap();
    let node = document.root().pointer("/a/é/1").unwrap();
    let span = node.span().unwrap();
    assert_eq!(
        (span.start.line, span.start.column, span.start.offset),
        (2, 10, 13)
    );
    assert_eq!(
        (span.end.line, span.end.column, span.end.offset),
        (2, 12, 15)
    );
    assert_eq!(node.position(), Some(span.start));

    let error = ParseOptions::new()
        .name("conf.yaml")
        .parse("a: 1\nb: [\n")
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Syntax);
    assert_eq!(error.file(), Some("conf.yaml"));
    assert!(error.to_string().starts_with("conf.yaml:"), "{error}");
    let at = error.position().unwrap();
    assert!(at.line >= 2, "{error}");
    let boxed: Box<dyn std::error::Error + Send + Sync> = Box::new(error);
    assert!(!boxed.to_string().is_empty());
}

#[test]
fn reads_files() {
    let directory = std::env::temp_dir().join(format!("fyamloxide-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let file = directory.join("a.yaml");
    fs::write(&file, "a: 1\n").unwrap();
    let document = Document::from_file(&file).unwrap();
    assert!(document.name().is_some_and(|name| name.ends_with("a.yaml")));

    fs::write(&file, "a: 1\na: 2\n").unwrap();
    let error = Document::from_file(&file).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::DuplicateKey);
    assert!(error.file().is_some_and(|name| name.ends_with("a.yaml")));

    let mut limits = Limits::default();
    limits.max_input_bytes = 3;
    let error = ParseOptions::new()
        .limits(limits)
        .parse_file(&file)
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Limit);
    fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        Document::from_file(&file).unwrap_err().kind(),
        ErrorKind::Io
    );
}

#[test]
fn reads_several_documents() {
    let documents = parse_all("a\n---\nb\n---\n- c\n").unwrap();
    assert_eq!(documents.len(), 3);
    assert_eq!(documents[2].root().get(0).and_then(Node::as_str), Some("c"));
    assert_eq!(kind_of("a\n---\nb\n"), ErrorKind::Syntax);
    assert!(parse_all("").unwrap().is_empty());
    assert!(parse_all("# only a comment\n").unwrap().is_empty());
    assert!(Document::parse("").unwrap().root().is_null());

    // One at a time; an error ends the stream.
    let options = ParseOptions::new();
    let mut stream = options.documents("a: 1\n---\n[\n---\nb\n");
    assert!(stream.next().unwrap().is_ok());
    assert!(stream.next().unwrap().is_err());
    assert!(stream.next().is_none());
    assert!(stream.next().is_none());
}

#[test]
fn types_scalars_by_the_schema() {
    let input = "[yes, 010, 1_000, 'yes']";
    let types = |schema| {
        let document = ParseOptions::new().schema(schema).parse(input).unwrap();
        let items = document.root().as_sequence().unwrap().to_vec();
        items
            .iter()
            .map(|item| match item.resolve(schema).unwrap() {
                Scalar::Bool(value) => format!("bool {value}"),
                Scalar::Int(value) => format!("int {value}"),
                Scalar::Str(value) => format!("str {value}"),
                other => format!("{other:?}"),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        types(Schema::Core),
        ["str yes", "int 10", "str 1_000", "str yes"]
    );
    assert_eq!(
        types(Schema::Yaml11),
        ["bool true", "int 8", "int 1000", "str yes"]
    );
    assert_eq!(
        types(Schema::Failsafe),
        ["str yes", "str 010", "str 1_000", "str yes"]
    );
}

#[test]
fn follows_aliases_and_merge_keys() {
    let input = "base: &base {a: 1, b: 2}\nderived:\n  <<: *base\n  b: 3\n";
    let merging = ParseOptions::new().merge_keys(true).parse(input).unwrap();
    assert_eq!(
        merging
            .pointer("/derived/a")
            .unwrap()
            .and_then(Node::as_i64),
        Some(1)
    );
    assert_eq!(
        merging
            .pointer("/derived/b")
            .unwrap()
            .and_then(Node::as_i64),
        Some(3)
    );
    let resolved = merging.resolved().unwrap();
    assert_eq!(
        resolved.to_json().unwrap().trim_end(),
        r#"{"base": {"a": 1, "b": 2}, "derived": {"a": 1, "b": 3}}"#
    );
    // The tree keeps what was written.
    let kept = merging.pointer("/derived").unwrap().unwrap();
    assert_eq!(kept.as_mapping().unwrap().len(), 2);
    assert_eq!(kept.get("<<").and_then(Node::alias_name), Some("base"));

    // Without merge keys, `<<` is a key like any other.
    let plain = Document::parse(input).unwrap();
    assert_eq!(plain.pointer("/derived/a").unwrap(), None);
}

#[test]
fn has_options_for_a_stricter_language() {
    let strict = || ParseOptions::new().aliases(false).custom_tags(false);
    assert_eq!(
        strict().parse("a: &x 1\nb: *x\n").unwrap_err().kind(),
        ErrorKind::Alias
    );
    assert_eq!(
        strict().parse("a: !x 1\n").unwrap_err().kind(),
        ErrorKind::Tag
    );
    assert!(strict().parse("a: !!str 1\n").is_ok());
    assert_eq!(kind_of("a: 1\na: 2\n"), ErrorKind::DuplicateKey);
    assert_eq!(kind_of("1: a\n0x1: b\n"), ErrorKind::DuplicateKey);
    assert!(Document::parse("'1': a\n1: b\n").is_ok());
    let lenient = ParseOptions::new().duplicate_keys(true);
    assert!(lenient.parse("a: 1\na: 2\n").is_ok());
    assert_eq!(kind_of("*x"), ErrorKind::Alias);
    assert_eq!(kind_of("a: &x [*x]"), ErrorKind::Alias);
}

#[test]
fn builds_and_changes_documents() {
    let mut document = Document::parse("# the list\nlist: [a] # short\n").unwrap();
    let list = document.root_mut().get_mut("list").unwrap();
    list.as_sequence_mut().unwrap().push("b: c".into());
    list.set_style(Style::Block);
    document
        .root_mut()
        .as_mapping_mut()
        .unwrap()
        .push(("new".into(), Node::from(None::<u8>)));
    assert_eq!(
        document.to_yaml().unwrap(),
        "# the list\nlist: # short\n- a\n- \"b: c\"\nnew: null\n"
    );

    let built = Document::new(Node::mapping([
        ("yes".into(), "yes".into()),
        ("number".into(), "12".into()),
        ("text".into(), "two\nlines\n".into()),
        (
            "floats".into(),
            Node::sequence([1.0.into(), f64::NAN.into()]),
        ),
    ]));
    let yaml = built.to_yaml().unwrap();
    assert_eq!(
        yaml,
        "\"yes\": \"yes\"\nnumber: \"12\"\ntext: |\n  two\n  lines\nfloats:\n- 1.0\n- .nan\n"
    );
    assert_eq!(
        built.root().get("text").and_then(Node::as_str),
        Some("two\nlines\n")
    );
}

#[test]
fn chooses_how_to_write() {
    let document = Document::parse("a: {b: [c]} # note\n").unwrap();
    let block = EmitOptions::new().style(CollectionStyle::Block).indent(4);
    assert_eq!(
        document.to_yaml_with(&block).unwrap(),
        "a: # note\n    b:\n    - c\n"
    );
    let flow = EmitOptions::new()
        .style(CollectionStyle::Flow)
        .comments(false)
        .explicit_start(true);
    assert_eq!(
        document.to_yaml_with(&flow).unwrap(),
        "---\n{a: {b: [c]}}\n"
    );
    let both = [document.clone(), document];
    let options = EmitOptions::new().comments(false);
    assert_eq!(
        to_yaml_all(&both, &options).unwrap(),
        "a: {b: [c]}\n---\na: {b: [c]}\n"
    );
}

#[test]
fn writes_json() {
    let document = Document::parse("a: [1, -2.5, true, null, x]\nb: {1: '1'}\n").unwrap();
    assert_eq!(
        document.to_json().unwrap().trim_end(),
        r#"{"a": [1, -2.5, true, null, "x"], "b": {"1": "1"}}"#
    );
    let pretty = document.to_json_pretty().unwrap();
    assert!(pretty.contains("\n  \"a\": [\n"), "{pretty}");
    for refused in ["a: .inf", "? [1]\n: 2", "a: !own 1", "{1: a, '1': b}"] {
        let error = Document::parse(refused).unwrap().to_json().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Emit, "{refused}: {error}");
    }
}

#[test]
fn refuses_to_write_what_it_could_not_read() {
    let emit = |node: Node| Document::new(node).to_yaml().unwrap_err();
    assert_eq!(emit(Node::alias("a b")).kind(), ErrorKind::Emit);
    let mut node = Node::sequence([]);
    node.set_tag(Some("tag:yaml.org,2002:str"));
    assert!(emit(node).message().contains("does not fit"));
    let mut node = Node::null();
    node.comments_mut().right = Some("\u{0}".into());
    assert!(emit(node).message().contains("control"));
}

/// libfyaml counts these characters as line breaks in YAML 1.1, and only in some
/// places; the positions count them as characters everywhere.
#[test]
fn counts_lines_alike_in_every_version_of_yaml() {
    let place = |at: Position| (at.line, at.column, at.offset);
    for c in ['\u{85}', '\u{2028}', '\u{2029}'] {
        for head in ["%YAML 1.1\n---\n", "---\n"] {
            let text = format!("{head}a: \"x{c} y\"\nb: \"{c} \"\nc: [d, e]\n");
            let document = Document::parse(&text).unwrap();
            let first = head.matches('\n').count() + 1;
            for (row, key) in ["a", "b", "c"].into_iter().enumerate() {
                let node = document.root().get(key).unwrap();
                let span = node.span().unwrap();
                let line = text.lines().nth(first - 1 + row).unwrap();
                let start: usize = text
                    .split_inclusive('\n')
                    .take(first - 1 + row)
                    .map(str::len)
                    .sum();
                assert_eq!(place(span.start), (first + row, 4, start + 3), "{text:?}");
                let end = (first + row, line.chars().count() + 1, start + line.len());
                assert_eq!(place(span.end), end, "{text:?}");
            }
        }
    }
    // Found by a property: the end was before the start.
    let document = Document::parse("%YAML 1.1\n--- \u{85}a").unwrap();
    let span = document.root().span().unwrap();
    assert!(span.start <= span.end, "{span:?}");
}

#[test]
fn a_tree_without_a_text_has_no_places() {
    let node = Node::sequence(["a".into()]);
    assert_eq!(node.span(), None);
    assert_eq!(node.position(), None);
    assert!(matches!(node.content(), Content::Sequence(_)));
    assert!(matches!(node.clone().into_content(), Content::Sequence(_)));
    assert_eq!(Document::new(node).validate().map_err(|e| e.kind()), Ok(()));
}

#[test]
fn writes_what_libfyaml_reads_beyond_the_specification() {
    // Characters that YAML does not allow are left out of comments.
    let read = Document::parse("# a\u{1}b\u{feff}\nc: 1 # d\u{7f}\n").unwrap();
    assert_eq!(read.to_yaml().unwrap(), "# ab\nc: 1 # d\n");
    // A name is written as it was read.
    for c in ['\u{7f}', '\u{2028}', '\u{feff}', '\u{ffff}'] {
        let text = format!("a: &n{c}m 1\nb: *n{c}m\n");
        let read = Document::parse(&text).unwrap();
        assert_eq!(read.to_yaml().unwrap(), text);
    }
}

#[test]
fn quotes_a_colon_at_the_start_in_flow() {
    let mut tagged = Node::scalar(":a");
    tagged.set_tag(Some("!t"));
    let mut anchored = Node::scalar(":b");
    anchored.set_anchor(Some("x"));
    let document = Document::new(Node::sequence([tagged, anchored]));
    let yaml = document
        .to_yaml_with(&EmitOptions::new().style(CollectionStyle::Flow))
        .unwrap();
    assert_eq!(yaml, "[!t \":a\", &x \":b\"]\n");
    assert_eq!(Document::parse(&yaml).unwrap(), document);
}

#[test]
fn reads_back_tags_that_need_escapes() {
    for tag in [
        "!a b",
        "!!",
        "!é",
        "!a!é",
        "x:é%>",
        "tag:yaml.org,2002:é",
        "!%21",
        "a  é",
    ] {
        let mut node = Node::scalar("v");
        node.set_tag(Some(tag));
        let document = Document::new(node);
        let yaml = document.to_yaml().unwrap();
        assert_eq!(Document::parse(&yaml).unwrap(), document, "{yaml}");
    }
    // Where libfyaml reads an escape wrongly, writing is refused.
    let mut node = Node::scalar("v");
    node.set_tag(Some("!éé"));
    let error = Document::new(node).to_yaml().unwrap_err();
    assert!(error.message().contains("read the tag"), "{error}");
}
