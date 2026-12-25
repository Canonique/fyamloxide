// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! Turns a tree into the events of the emitter, and checks what YAML cannot
//! hold. Pure Rust, so that miri can run it.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ffi::CString;
use std::fmt::Write as _;

use crate::comments;
use crate::error::{Error, ErrorKind, Result};
use crate::node::{Content, Node, Style, float_text, short_tag};
use crate::options::{CollectionStyle, DEPTH_CEILING, EmitOptions};
use crate::resolve::{is_core_tag, tag_fits};
use crate::schema::{Scalar, Schema};

/// What the emitter is told.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum EmitEvent<'a> {
    StreamStart,
    StreamEnd,
    DocumentStart {
        implicit: bool,
    },
    DocumentEnd,
    Scalar {
        style: Style,
        text: Cow<'a, str>,
        anchor: Option<CString>,
        tag: Option<CString>,
    },
    Alias {
        name: CString,
    },
    Start {
        mapping: bool,
        flow: bool,
        anchor: Option<CString>,
        tag: Option<CString>,
    },
    End {
        mapping: bool,
        /// Whether a flow collection may be written on one line.
        oneline: bool,
    },
}

/// Takes the events: the emitter of libfyaml, or a list in a test.
pub(crate) trait Sink {
    fn event(&mut self, event: EmitEvent<'_>) -> Result<()>;
}

fn refuse(message: impl Into<String>, node: &Node) -> Error {
    Error::new(ErrorKind::Emit, message, node.position())
}

/// The name of an anchor or an alias. Every name that libfyaml reads is
/// written: it also takes `U+007F`, `U+FEFF`, `U+FFFE` and `U+FFFF` in one.
fn name(text: &str, node: &Node) -> Result<CString> {
    let valid = !text.is_empty()
        && text.chars().all(|c| {
            matches!(c, '\u{7f}' | '\u{2028}' | '\u{2029}')
                || (!c.is_control()
                    && !c.is_whitespace()
                    && !matches!(c, ',' | '[' | ']' | '{' | '}'))
        });
    match CString::new(text) {
        Ok(name) if valid => Ok(name),
        _ => Err(refuse(format!("{text:?} cannot name an anchor"), node)),
    }
}

/// Whether a byte of a tag is written as it is. `verbatim` is a tag written as
/// `!<...>`, which may hold more.
fn is_plain(byte: u8, verbatim: bool) -> bool {
    byte.is_ascii_alphanumeric()
        || b"-#;/?:@&=+$_.~*'()".contains(&byte)
        || (verbatim && b"!,[]".contains(&byte))
}

/// Appends a tag as `!<...>`, with the characters it may not hold written as
/// `%XX`. libfyaml passes over the character that follows an escape, so it
/// cannot read an escape outside ASCII there; a character before it is then
/// escaped too, which shifts what it passes over. `None` if that is no help, as
/// with two such characters in a row.
fn verbatim_tag(tag: &str) -> Option<String> {
    // A state is whether the last character is an escape that libfyaml reads as
    // one. `cost` holds the fewest escapes that reach each state, and
    // `steps[i][state]` how character `i` led there: the state before it and
    // whether it is escaped.
    let mut cost = [Some(0usize), None];
    let mut steps: Vec<[Option<(bool, bool)>; 2]> = Vec::new();
    for c in tag.chars() {
        let raw = c.is_ascii() && is_plain(c as u8, true);
        let mut next: [Option<usize>; 2] = [None; 2];
        let mut step = [None; 2];
        for before in [false, true] {
            let Some(spent) = cost[usize::from(before)] else {
                continue;
            };
            for escaped in [false, true] {
                if (!escaped && !raw) || (escaped && before && !c.is_ascii()) {
                    continue;
                }
                let after = usize::from(escaped && !before);
                let spent = spent + usize::from(escaped);
                if next[after].is_none_or(|least| spent < least) {
                    next[after] = Some(spent);
                    step[after] = Some((before, escaped));
                }
            }
        }
        cost = next;
        steps.push(step);
    }
    let mut state = match cost {
        [Some(read), Some(passed)] => passed < read,
        [read, _] => read.is_none(),
    };
    let mut escapes = vec![false; steps.len()];
    for (step, escape) in steps.iter().zip(&mut escapes).rev() {
        (state, *escape) = step[usize::from(state)]?;
    }
    let mut written = String::from("!<");
    for (c, escape) in tag.chars().zip(escapes) {
        if escape {
            for byte in c.encode_utf8(&mut [0; 4]).bytes() {
                // Writing to a string does not fail.
                let _ = write!(written, "%{byte:02X}");
            }
        } else {
            written.push(c);
        }
    }
    written.push('>');
    Some(written)
}

/// A tag as it is written: `!`, `!!name`, `!local` or `!<uri>`.
fn written_tag(tag: &str, node: &Node) -> Result<CString> {
    // The emitter of libfyaml writes a short form only if a letter or `_`
    // starts what follows the handle.
    let short = |handle: &str, rest: &str| {
        let plain = rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && rest.bytes().all(|byte| is_plain(byte, false));
        plain.then(|| format!("{handle}{rest}"))
    };
    if tag.is_empty() {
        return Err(refuse("a tag cannot be empty", node));
    }
    if tag == "tag:yaml.org,2002:" {
        return Err(refuse(format!("{tag:?} is not a tag"), node));
    }
    let written = if tag == "!" {
        Some("!".to_owned())
    } else if let Some(rest) = tag.strip_prefix("tag:yaml.org,2002:") {
        short("!!", rest).or_else(|| verbatim_tag(tag))
    } else if let Some(rest) = tag.strip_prefix('!') {
        short("!", rest).or_else(|| verbatim_tag(tag))
    } else {
        verbatim_tag(tag)
    };
    let Some(written) = written else {
        let message = format!("libfyaml cannot read the tag {tag:?} back");
        return Err(refuse(message, node));
    };
    // libfyaml undoes the escapes once and writes the result as it is, so the
    // `%` of each escape is escaped again.
    CString::new(written.replace('%', "%25")).map_err(|_| refuse("a tag cannot hold NUL", node))
}

/// Names of anchors that the emitter of libfyaml refuses, although its parser
/// reads them, and what it is given in their place.
#[derive(Debug)]
pub(crate) struct Renames {
    /// What every placeholder starts with; nothing in the tree holds it.
    marker: String,
    names: Vec<String>,
}

impl Renames {
    fn new(roots: &[&Node]) -> Renames {
        let mut marker = String::from("fyoxide");
        while roots.iter().any(|root| holds(root, &marker)) {
            marker.push('q');
        }
        Renames {
            marker,
            names: Vec::new(),
        }
    }

    fn placeholder(&self, index: usize) -> String {
        format!("{}{index}_", self.marker)
    }

    fn written(&mut self, name: &str) -> String {
        let taken = name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte));
        if taken {
            return name.to_owned();
        }
        let index = self.names.iter().position(|known| known == name);
        let index = index.unwrap_or_else(|| {
            self.names.push(name.to_owned());
            self.names.len() - 1
        });
        self.placeholder(index)
    }

    /// Puts the names back into what was written.
    pub(crate) fn restore(&self, mut text: String) -> String {
        for (index, name) in self.names.iter().enumerate() {
            text = text.replace(&self.placeholder(index), name);
        }
        text
    }
}

/// Whether any text of a tree holds `marker`.
fn holds(node: &Node, marker: &str) -> bool {
    let found = |text: &str| text.contains(marker);
    let comments = node.comments();
    let noted = [&comments.top, &comments.right, &comments.bottom];
    node.tag().is_some_and(found)
        || node.anchor().is_some_and(found)
        || noted.into_iter().flatten().any(|text| found(text))
        || match node.content() {
            Content::Scalar(text) | Content::Alias(text) => found(text),
            Content::Sequence(items) => items.iter().any(|item| holds(item, marker)),
            Content::Mapping(entries) => entries
                .iter()
                .any(|(key, value)| holds(key, marker) || holds(value, marker)),
        }
}

struct Writer<'s, S: Sink> {
    sink: &'s mut S,
    style: CollectionStyle,
    /// How many flow collections the node being written is in.
    flow: usize,
    renames: Renames,
    comments: bool,
}

impl<S: Sink> Writer<'_, S> {
    fn name(&mut self, text: &str, node: &Node) -> Result<CString> {
        // Checked before it is renamed.
        name(text, node)?;
        name(&self.renames.written(text), node)
    }

    /// Writes a node; `place` says where it is.
    fn write(&mut self, node: &Node, depth: usize, place: Place) -> Result<()> {
        let anchor = node
            .anchor()
            .map(|text| self.name(text, node))
            .transpose()?;
        if let Some(tag) = node.tag() {
            // What could not be read back is not written.
            if !tag_fits(tag, node) {
                let message = format!(
                    "the tag {} does not fit {}",
                    short_tag(tag),
                    node.kind_name()
                );
                return Err(refuse(message, node));
            }
        }
        let tag = node.tag().map(|text| written_tag(text, node)).transpose()?;
        let mapping = matches!(node.content(), Content::Mapping(_));
        match node.content() {
            Content::Scalar(text) => {
                let mut style = scalar_style(node.style(), text);
                // A block scalar has no place in `[ ]` or `{ }`, and after a
                // tag or an anchor libfyaml writes a plain scalar there that
                // starts with `:` so that it reads as something else.
                let block = matches!(style, Style::Literal | Style::Folded);
                let colon = style == Style::Plain && text.starts_with(':');
                if self.flow > 0 && (block || colon) {
                    style = Style::DoubleQuoted;
                }
                // An empty plain scalar as an entry of a sequence is written
                // out: `[ ]` cannot hold it, and libfyaml does not read a
                // block sequence that ends with one inside a mapping.
                let mut text = text.as_str();
                if place == Place::Item && text.is_empty() && style == Style::Plain {
                    match node.tag() {
                        None | Some("tag:yaml.org,2002:null") => text = "null",
                        // With another tag, `null` is another value.
                        Some(_) => style = Style::DoubleQuoted,
                    }
                }
                self.sink.event(EmitEvent::Scalar {
                    style,
                    text: Cow::Borrowed(text),
                    anchor,
                    tag,
                })
            }
            Content::Alias(target) => {
                if anchor.is_some() || tag.is_some() {
                    return Err(refuse("an alias cannot have an anchor or a tag", node));
                }
                let name = self.name(target, node)?;
                self.sink.event(EmitEvent::Alias { name })
            }
            Content::Sequence(_) | Content::Mapping(_) => {
                if depth >= DEPTH_CEILING {
                    let message = format!("the tree nests deeper than {DEPTH_CEILING} levels");
                    return Err(refuse(message, node));
                }
                // libfyaml does not read every block sequence that is a key
                // back, so a collection that is a key is written in flow.
                let flow = place == Place::Key
                    || self.flow > 0
                    || match self.style {
                        CollectionStyle::Block => false,
                        CollectionStyle::Flow => true,
                        CollectionStyle::Preserve => node.style() == Style::Flow,
                    };
                self.sink.event(EmitEvent::Start {
                    mapping,
                    flow,
                    anchor,
                    tag,
                })?;
                self.flow += usize::from(flow);
                if let Some(items) = node.as_sequence() {
                    for item in items {
                        self.write(item, depth + 1, Place::Item)?;
                    }
                }
                for (key, value) in node.as_mapping().unwrap_or_default() {
                    self.write(key, depth + 1, Place::Key)?;
                    self.write(value, depth + 1, Place::Value)?;
                }
                self.flow -= usize::from(flow);
                // A collection with comments inside stays on several lines, so
                // that they can stay where they are.
                let oneline = flow && !(self.comments && comments::has_comments_inside(node));
                self.sink.event(EmitEvent::End { mapping, oneline })
            }
        }
    }
}

/// Where a node is in the tree.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Root,
    Item,
    Key,
    Value,
}

/// Whether text has lines that libfyaml does not fold back to the same text:
/// those that start with a space or are empty at the start.
fn unfoldable(text: &str) -> bool {
    text.starts_with('\n') || text.split('\n').any(|line| line.starts_with([' ', '\t']))
}

/// The style a scalar is written in: the one asked for, unless libfyaml would
/// write it so that it reads back otherwise.
fn scalar_style(style: Style, text: &str) -> Style {
    // libfyaml folds some of these wrongly.
    let style = if style == Style::Folded && unfoldable(text) {
        Style::Literal
    } else {
        style
    };
    match style {
        // Of only space or only line breaks, in a block or nothing.
        Style::Literal | Style::Folded if text.trim().is_empty() => Style::DoubleQuoted,
        // After empty lines it leaves out the indentation that a space at the
        // start of the next line needs.
        Style::Literal
            if text.starts_with('\n') && text.trim_start_matches('\n').starts_with([' ', '\t']) =>
        {
            Style::DoubleQuoted
        }
        // It breaks the lines of these wrongly.
        Style::SingleQuoted if text.contains('\n') => Style::DoubleQuoted,
        // Plain, it writes these where they end a document.
        Style::Any | Style::Block | Style::Flow | Style::Plain
            if text.contains('\n') || text.starts_with("---") || text.starts_with("...") =>
        {
            Style::DoubleQuoted
        }
        Style::Any | Style::Block | Style::Flow => Style::Plain,
        other => other,
    }
}

/// Writes documents as a YAML stream; the names to put back into it are
/// returned.
pub(crate) fn yaml<S: Sink>(
    sink: &mut S,
    roots: &[&Node],
    options: &EmitOptions,
) -> Result<Renames> {
    let mut writer = Writer {
        sink,
        style: options.style,
        flow: 0,
        renames: Renames::new(roots),
        comments: options.comments,
    };
    writer.sink.event(EmitEvent::StreamStart)?;
    for (index, root) in roots.iter().enumerate() {
        // An empty first document with no `---` would not be there.
        let empty = matches!(root.content(), Content::Scalar(text) if text.is_empty())
            && root.is_plain()
            && root.anchor().is_none()
            && root.tag().is_none();
        let implicit = index == 0 && !options.explicit_start && !empty;
        writer.sink.event(EmitEvent::DocumentStart { implicit })?;
        writer.write(root, 0, Place::Root)?;
        writer.sink.event(EmitEvent::DocumentEnd)?;
    }
    writer.sink.event(EmitEvent::StreamEnd)?;
    Ok(writer.renames)
}

/// A scalar as JSON writes it, and whether it is in quotes.
fn json_scalar(node: &Node, schema: Schema) -> Result<(Cow<'_, str>, bool)> {
    Ok(match node.resolve(schema)? {
        Scalar::Null => (Cow::Borrowed("null"), false),
        Scalar::Bool(value) => (Cow::Owned(value.to_string()), false),
        Scalar::Int(value) => (Cow::Owned(value.to_string()), false),
        Scalar::Float(value) if value.is_finite() => (Cow::Owned(float_text(value)), false),
        Scalar::Float(_) => return Err(refuse("JSON has no infinity and no NaN", node)),
        Scalar::Str(text) => (Cow::Borrowed(text), true),
    })
}

fn json_tag(node: &Node) -> Result<()> {
    match node.tag() {
        Some(tag) if !is_core_tag(tag) => Err(refuse(
            format!("JSON has no tags, found {}", short_tag(tag)),
            node,
        )),
        _ => Ok(()),
    }
}

fn json_node<S: Sink>(sink: &mut S, node: &Node, schema: Schema, depth: usize) -> Result<()> {
    json_tag(node)?;
    let quoted = |text, quoted| EmitEvent::Scalar {
        style: if quoted {
            Style::DoubleQuoted
        } else {
            Style::Plain
        },
        text,
        anchor: None,
        tag: None,
    };
    match node.content() {
        Content::Scalar(_) => {
            let (text, is_string) = json_scalar(node, schema)?;
            sink.event(quoted(text, is_string))
        }
        Content::Alias(name) => Err(refuse(format!("*{name} is not resolved"), node)),
        Content::Sequence(_) | Content::Mapping(_) => {
            if depth >= DEPTH_CEILING {
                let message = format!("the tree nests deeper than {DEPTH_CEILING} levels");
                return Err(refuse(message, node));
            }
            let mapping = matches!(node.content(), Content::Mapping(_));
            sink.event(EmitEvent::Start {
                mapping,
                flow: true,
                anchor: None,
                tag: None,
            })?;
            if let Some(items) = node.as_sequence() {
                for item in items {
                    json_node(sink, item, schema, depth + 1)?;
                }
            }
            let mut keys = HashSet::new();
            for (key, value) in node.as_mapping().unwrap_or_default() {
                json_tag(key)?;
                if !matches!(key.content(), Content::Scalar(_)) {
                    let message = format!("a key of JSON is a string, not {}", key.kind_name());
                    return Err(refuse(message, key));
                }
                let (text, _) = json_scalar(key, schema)?;
                if !keys.insert(text.clone()) {
                    let message = format!("two keys are {text:?} in JSON");
                    return Err(refuse(message, key));
                }
                sink.event(quoted(text, true))?;
                json_node(sink, value, schema, depth + 1)?;
            }
            let oneline = false;
            sink.event(EmitEvent::End { mapping, oneline })
        }
    }
}

/// Writes a tree without aliases as JSON.
pub(crate) fn json<S: Sink>(sink: &mut S, root: &Node, schema: Schema) -> Result<()> {
    sink.event(EmitEvent::StreamStart)?;
    sink.event(EmitEvent::DocumentStart { implicit: true })?;
    json_node(sink, root, schema, 0)?;
    sink.event(EmitEvent::DocumentEnd)?;
    sink.event(EmitEvent::StreamEnd)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keeps a line for each event.
    #[derive(Default)]
    struct Lines(Vec<String>);

    impl Sink for Lines {
        fn event(&mut self, event: EmitEvent<'_>) -> Result<()> {
            self.0.push(format!("{event:?}"));
            Ok(())
        }
    }

    fn message(root: &Node) -> String {
        let error = yaml(&mut Lines::default(), &[root], &EmitOptions::new()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Emit);
        error.message().to_owned()
    }

    #[test]
    fn writes_tags_as_yaml_does() {
        let node = Node::null();
        let cases = [
            ("!", "!"),
            ("tag:yaml.org,2002:str", "!!str"),
            ("!local", "!local"),
            // What a short form cannot hold goes into `!<...>`, where `!`
            // needs no escape.
            ("!a b!", "!<!a%2520b!>"),
            ("tag:yaml.org,2002:a!", "!<tag:yaml.org,2002:a!>"),
            (
                "tag:example.com,2000:a b",
                "!<tag:example.com,2000:a%2520b>",
            ),
            ("x:é%>", "!<x:%25C3%25A9%2525%253E>"),
        ];
        for (tag, expected) in cases {
            assert_eq!(
                written_tag(tag, &node).unwrap().to_str(),
                Ok(expected),
                "{tag}"
            );
        }
        assert!(written_tag("", &node).is_err());
        assert!(written_tag("tag:yaml.org,2002:", &node).is_err());
        // libfyaml does not read an escape outside ASCII that follows one.
        assert!(written_tag("!éé", &node).is_err());
        // An escape more shifts what it passes over.
        assert_eq!(
            written_tag("! é", &node).unwrap().to_str(),
            Ok("!<%2521%2520%25C3%25A9>")
        );
        assert!(written_tag("!éaé", &node).is_ok());
    }

    #[test]
    fn refuses_what_yaml_cannot_hold() {
        for bad in ["", "a b", "a,b", "a[", "a\n", "a\0"] {
            let mut node = Node::null();
            node.set_anchor(Some(bad));
            assert!(message(&node).contains("anchor"), "{bad:?}");
            assert!(message(&Node::alias(bad)).contains("anchor"));
        }
        let mut alias = Node::alias("a");
        alias.set_tag(Some("!t"));
        assert!(message(&alias).contains("alias"));
        let mut deep = Node::null();
        for _ in 0..600 {
            deep = Node::sequence([deep]);
        }
        assert!(message(&deep).contains("deeper"));
        let error = json(&mut Lines::default(), &deep, Schema::Core).unwrap_err();
        assert!(error.message().contains("deeper"));
    }

    #[test]
    fn json_types_scalars_and_keys() {
        let tree = Node::mapping([
            (Node::scalar("1"), Node::scalar("0x1F")),
            (
                Node::scalar("~"),
                Node::sequence([Node::scalar("1e3"), Node::string("1")]),
            ),
            (Node::scalar("true"), Node::scalar("~")),
        ]);
        let mut lines = Lines::default();
        json(&mut lines, &tree, Schema::Core).unwrap();
        let all = lines.0.join("\n");
        for part in [
            r#""1", anchor"#,
            r#""31""#,
            r#""null""#,
            r#""1000.0""#,
            r#""true""#,
        ] {
            assert!(all.contains(part), "{part}: {all}");
        }
        let failures = [
            Node::scalar(".inf"),
            Node::mapping([(Node::sequence([]), Node::null())]),
            Node::mapping([
                (Node::scalar("1"), Node::null()),
                (Node::string("1"), Node::null()),
            ]),
            Node::alias("a"),
        ];
        for node in failures {
            assert!(
                json(&mut Lines::default(), &node, Schema::Core).is_err(),
                "{node:?}"
            );
        }
        let mut tagged = Node::scalar("1");
        tagged.set_tag(Some("!t"));
        let error = json(&mut Lines::default(), &tagged, Schema::Core).unwrap_err();
        assert!(error.message().contains("!t"));
    }
}
