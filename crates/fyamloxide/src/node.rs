// SPDX-FileCopyrightText: 2026 Progmasoft <support@progmasoft.com>
// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! The nodes of a document.

use crate::error::{Error, ErrorKind, Position, Result, Span};
use crate::schema::{Scalar, Schema, resolve_plain};

/// What a node is and holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// A scalar: its text, with quotes, escapes and folding applied.
    Scalar(String),
    /// A sequence: its items.
    Sequence(Vec<Node>),
    /// A mapping: its keys and values, in order.
    Mapping(Vec<(Node, Node)>),
    /// An alias `*name`: the name of the anchor.
    Alias(String),
}

impl Default for Content {
    fn default() -> Content {
        Content::Scalar(String::new())
    }
}

/// How a node is written.
///
/// For a scalar this decides its type: only a plain one (every style but the
/// quoted and block ones) can be something other than a string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Style {
    /// No preference.
    #[default]
    Any,
    /// A scalar without quotes.
    Plain,
    /// A scalar in `'single quotes'`.
    SingleQuoted,
    /// A scalar in `"double quotes"`.
    DoubleQuoted,
    /// A `|` block scalar.
    Literal,
    /// A `>` block scalar.
    Folded,
    /// A collection in the indented form.
    Block,
    /// A collection in `[...]` or `{...}`.
    Flow,
}

/// The comments that belong to a node, each without its `#`. A comment of more
/// than one line has its lines separated by `\n`.
/// Reading leaves out characters that YAML does not allow in a comment (control
/// characters, byte order marks); writing refuses them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Comments {
    /// On the lines above the node.
    pub top: Option<String>,
    /// After the node, on the same line.
    pub right: Option<String>,
    /// Below the last entry of a collection, or at the end of the document.
    pub bottom: Option<String>,
}

impl Comments {
    pub(crate) fn is_empty(&self) -> bool {
        self.top.is_none() && self.right.is_none() && self.bottom.is_none()
    }
}

static NO_COMMENTS: Comments = Comments {
    top: None,
    right: None,
    bottom: None,
};

/// What only some nodes have, kept apart so that a node stays small.
#[derive(Debug, Clone, Default)]
struct Meta {
    span: Option<Span>,
    comments: Comments,
}

/// A node of a document: a scalar, a sequence, a mapping or an alias, with
/// its tag, its anchor, its style, its comments and, when it was read, its
/// position.
///
/// Two nodes are equal when they hold the same data: content, tag, anchor and,
/// for scalars, whether they are plain. Positions, comments and the other
/// differences of style do not count. The default node is null.
///
/// Dropping, cloning and comparing a node use one stack frame per level of
/// nesting. Parsed documents are bounded by
/// [`Limits::max_depth`](crate::Limits::max_depth); trees you build yourself
/// are as deep as you make them.
#[derive(Debug, Clone, Default)]
pub struct Node {
    content: Content,
    tag: Option<Box<str>>,
    anchor: Option<Box<str>>,
    style: Style,
    meta: Option<Box<Meta>>,
}

impl PartialEq for Node {
    fn eq(&self, other: &Node) -> bool {
        self.content == other.content
            && self.tag == other.tag
            && self.anchor == other.anchor
            && match &self.content {
                // Quotes matter where they change what the text means.
                Content::Scalar(text) => {
                    self.is_plain() == other.is_plain() || is_always_string(text)
                }
                _ => true,
            }
    }
}

/// Whether a scalar is the same string under every schema, plain or quoted.
fn is_always_string(text: &str) -> bool {
    let strings = [Schema::Core, Schema::Json, Schema::Yaml11]
        .into_iter()
        .all(|schema| matches!(resolve_plain(schema, text), Scalar::Str(_)));
    // Plain, these are the merge key and the value key of YAML 1.1.
    strings && !matches!(text, "<<" | "=")
}

impl Eq for Node {}

impl Node {
    pub(crate) fn with_content(content: Content, style: Style) -> Node {
        Node {
            content,
            style,
            ..Node::default()
        }
    }

    /// The null node, written `null`.
    #[must_use]
    pub fn null() -> Node {
        Node::scalar("null")
    }

    /// A plain scalar, typed by the schema of its document: `Node::scalar("12")`
    /// is a number. Use [`Node::string`] for text that must stay a string.
    #[must_use]
    pub fn scalar(text: impl Into<String>) -> Node {
        Node::with_content(Content::Scalar(text.into()), Style::Plain)
    }

    /// A string. It is quoted, or written as a block, when it would otherwise
    /// be read as something else.
    #[must_use]
    pub fn string(text: impl Into<String>) -> Node {
        let text = text.into();
        let style = string_style(&text);
        Node::with_content(Content::Scalar(text), style)
    }

    /// A sequence of `items`.
    #[must_use]
    pub fn sequence(items: impl IntoIterator<Item = Node>) -> Node {
        Node::with_content(Content::Sequence(items.into_iter().collect()), Style::Any)
    }

    /// A mapping of `entries`.
    #[must_use]
    pub fn mapping(entries: impl IntoIterator<Item = (Node, Node)>) -> Node {
        Node::with_content(Content::Mapping(entries.into_iter().collect()), Style::Any)
    }

    /// An alias of the anchor `name`.
    #[must_use]
    pub fn alias(name: impl Into<String>) -> Node {
        Node::with_content(Content::Alias(name.into()), Style::Any)
    }

    /// What the node holds.
    #[must_use]
    pub fn content(&self) -> &Content {
        &self.content
    }

    /// What the node holds, to change it.
    pub fn content_mut(&mut self) -> &mut Content {
        &mut self.content
    }

    /// The content, giving up the rest.
    #[must_use]
    pub fn into_content(self) -> Content {
        self.content
    }

    /// The text of a scalar as it is, whatever its type.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match &self.content {
            Content::Scalar(text) => Some(text),
            _ => None,
        }
    }

    /// The items of a sequence.
    #[must_use]
    pub fn as_sequence(&self) -> Option<&[Node]> {
        match &self.content {
            Content::Sequence(items) => Some(items),
            _ => None,
        }
    }

    /// The items of a sequence, to change them.
    pub fn as_sequence_mut(&mut self) -> Option<&mut Vec<Node>> {
        match &mut self.content {
            Content::Sequence(items) => Some(items),
            _ => None,
        }
    }

    /// The entries of a mapping.
    #[must_use]
    pub fn as_mapping(&self) -> Option<&[(Node, Node)]> {
        match &self.content {
            Content::Mapping(entries) => Some(entries),
            _ => None,
        }
    }

    /// The entries of a mapping, to change them.
    pub fn as_mapping_mut(&mut self) -> Option<&mut Vec<(Node, Node)>> {
        match &mut self.content {
            Content::Mapping(entries) => Some(entries),
            _ => None,
        }
    }

    /// The name of the anchor an alias refers to.
    #[must_use]
    pub fn alias_name(&self) -> Option<&str> {
        match &self.content {
            Content::Alias(name) => Some(name),
            _ => None,
        }
    }

    /// Whether this is a scalar without quotes, which may be typed.
    pub(crate) fn is_plain(&self) -> bool {
        !matches!(
            self.style,
            Style::SingleQuoted | Style::DoubleQuoted | Style::Literal | Style::Folded
        )
    }

    /// The value of a scalar under `schema`. A tag of the YAML repository,
    /// such as `!!str` or `!!int`, decides the type; other tags are the
    /// caller's to read and do not change the value.
    ///
    /// # Errors
    ///
    /// The node is not a scalar, or its text does not fit its tag.
    pub fn resolve(&self, schema: Schema) -> Result<Scalar<'_>> {
        let fail = |kind, message: String| Err(Error::new(kind, message, self.position()));
        let Content::Scalar(text) = &self.content else {
            return fail(
                ErrorKind::Type,
                format!("expected a scalar, found {}", self.kind_name()),
            );
        };
        let resolved = |text| resolve_plain(tag_schema(schema), text);
        let value = match self.tag.as_deref() {
            None if self.is_plain() => return Ok(resolve_plain(schema, text)),
            None | Some("!" | "tag:yaml.org,2002:str") => return Ok(Scalar::Str(text)),
            Some("tag:yaml.org,2002:null") => {
                matches!(resolved(text), Scalar::Null).then_some(Scalar::Null)
            }
            Some("tag:yaml.org,2002:bool") => match resolved(text) {
                value @ Scalar::Bool(_) => Some(value),
                _ => None,
            },
            Some("tag:yaml.org,2002:int") => match resolved(text) {
                value @ Scalar::Int(_) => Some(value),
                _ => None,
            },
            Some("tag:yaml.org,2002:float") => match resolved(text) {
                value @ Scalar::Float(_) => Some(value),
                // An integer is a valid float.
                Scalar::Int(_) => text.parse().ok().map(Scalar::Float),
                _ => None,
            },
            Some(_) if self.is_plain() => return Ok(resolve_plain(schema, text)),
            Some(_) => return Ok(Scalar::Str(text)),
        };
        match value {
            Some(value) => Ok(value),
            None => fail(
                ErrorKind::Tag,
                format!(
                    "`{text}` is not a value of the tag {}",
                    short_tag(self.tag.as_deref().unwrap_or_default())
                ),
            ),
        }
    }

    /// What kind of node this is, for messages.
    pub(crate) fn kind_name(&self) -> &'static str {
        match self.content {
            Content::Scalar(_) => "a scalar",
            Content::Sequence(_) => "a sequence",
            Content::Mapping(_) => "a mapping",
            Content::Alias(_) => "an alias",
        }
    }

    fn core(&self) -> Option<Scalar<'_>> {
        self.resolve(Schema::Core).ok()
    }

    /// Whether this is a null scalar of the core schema.
    #[must_use]
    pub fn is_null(&self) -> bool {
        matches!(self.core(), Some(Scalar::Null))
    }

    /// The text of a string of the core schema.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self.core()? {
            Scalar::Str(text) => Some(text),
            _ => None,
        }
    }

    /// The bool of the core schema.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self.core()? {
            Scalar::Bool(value) => Some(value),
            _ => None,
        }
    }

    /// The integer of the core schema, when it fits.
    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        match self.core()? {
            Scalar::Int(value) => value.try_into().ok(),
            _ => None,
        }
    }

    /// The integer of the core schema, when it fits.
    #[must_use]
    pub fn as_u64(&self) -> Option<u64> {
        match self.core()? {
            Scalar::Int(value) => value.try_into().ok(),
            _ => None,
        }
    }

    /// The number of the core schema as a float.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn as_f64(&self) -> Option<f64> {
        match self.core()? {
            Scalar::Float(value) => Some(value),
            Scalar::Int(value) => Some(value as f64),
            _ => None,
        }
    }

    /// The tag in full, such as `tag:yaml.org,2002:str` or `!local`.
    #[must_use]
    pub fn tag(&self) -> Option<&str> {
        self.tag.as_deref()
    }

    /// Gives the node a tag, or removes it. Write it in full: `!local`, or a
    /// URI such as `tag:yaml.org,2002:str`.
    pub fn set_tag(&mut self, tag: Option<&str>) {
        self.tag = tag.map(Into::into);
    }

    /// The name of the anchor on the node.
    #[must_use]
    pub fn anchor(&self) -> Option<&str> {
        self.anchor.as_deref()
    }

    /// Gives the node an anchor, or removes it.
    pub fn set_anchor(&mut self, anchor: Option<&str>) {
        self.anchor = anchor.map(Into::into);
    }

    /// How the node is written.
    #[must_use]
    pub fn style(&self) -> Style {
        self.style
    }

    /// Changes how the node is written. Changing a scalar between plain and
    /// quoted changes its type.
    pub fn set_style(&mut self, style: Style) {
        self.style = style;
    }

    /// Where the node starts and ends, when it was read.
    #[must_use]
    pub fn span(&self) -> Option<Span> {
        self.meta.as_ref().and_then(|meta| meta.span)
    }

    /// Where the node starts, when it was read.
    #[must_use]
    pub fn position(&self) -> Option<Position> {
        self.span().map(|span| span.start)
    }

    pub(crate) fn set_span(&mut self, span: Option<Span>) {
        if span.is_some() || self.meta.is_some() {
            self.meta.get_or_insert_default().span = span;
        }
    }

    /// The comments of the node.
    #[must_use]
    pub fn comments(&self) -> &Comments {
        self.meta
            .as_ref()
            .map_or(&NO_COMMENTS, |meta| &meta.comments)
    }

    /// The comments of the node, to change them.
    pub fn comments_mut(&mut self) -> &mut Comments {
        &mut self.meta.get_or_insert_default().comments
    }

    /// The value of the first entry of a mapping with the key `index`, or the
    /// item `index` of a sequence.
    ///
    /// A key is compared by its text. Aliases are not followed; see
    /// [`Document::pointer`](crate::Document::pointer) and
    /// [`Document::resolved`](crate::Document::resolved).
    #[must_use]
    pub fn get(&self, index: impl NodeIndex) -> Option<&Node> {
        index.index_into(self)
    }

    /// As [`Node::get`], to change what is found.
    pub fn get_mut(&mut self, index: impl NodeIndex) -> Option<&mut Node> {
        index.index_into_mut(self)
    }

    /// The node at a JSON Pointer (RFC 6901), such as `/servers/0/name`; `""`
    /// is this node. A step into a mapping is a key, one into a sequence an
    /// index; `~1` stands for `/` and `~0` for `~`. Aliases are not followed.
    #[must_use]
    pub fn pointer(&self, pointer: &str) -> Option<&Node> {
        steps(pointer)?.try_fold(self, |node, step| match &node.content {
            Content::Sequence(items) => items.get(sequence_index(&step)?),
            _ => step.index_into(node),
        })
    }

    /// As [`Node::pointer`], to change what is found.
    pub fn pointer_mut(&mut self, pointer: &str) -> Option<&mut Node> {
        steps(pointer)?.try_fold(self, |node, step| {
            if let Content::Sequence(_) = node.content {
                node.get_mut(sequence_index(&step)?)
            } else {
                node.get_mut(step.as_str())
            }
        })
    }
}

/// The steps of a JSON Pointer, unescaped.
pub(crate) fn steps(pointer: &str) -> Option<impl Iterator<Item = String>> {
    let rest = if pointer.is_empty() {
        None
    } else {
        Some(pointer.strip_prefix('/')?)
    };
    Some(
        rest.into_iter()
            .flat_map(|rest| rest.split('/'))
            .map(|step| step.replace("~1", "/").replace("~0", "~")),
    )
}

/// An index of a JSON Pointer: digits without a leading zero.
pub(crate) fn sequence_index(step: &str) -> Option<usize> {
    let digits = !step.is_empty() && step.bytes().all(|byte| byte.is_ascii_digit());
    (digits && (step == "0" || !step.starts_with('0')))
        .then(|| step.parse().ok())
        .flatten()
}

mod sealed {
    pub trait Sealed {}
}

/// What [`Node::get`] takes: a key (`&str`, `&String`) or a position
/// (`usize`).
pub trait NodeIndex: sealed::Sealed {
    #[doc(hidden)]
    fn index_into(self, node: &Node) -> Option<&Node>;
    #[doc(hidden)]
    fn index_into_mut(self, node: &mut Node) -> Option<&mut Node>;
}

impl sealed::Sealed for usize {}
impl NodeIndex for usize {
    fn index_into(self, node: &Node) -> Option<&Node> {
        node.as_sequence()?.get(self)
    }
    fn index_into_mut(self, node: &mut Node) -> Option<&mut Node> {
        node.as_sequence_mut()?.get_mut(self)
    }
}

impl sealed::Sealed for &str {}
impl NodeIndex for &str {
    fn index_into(self, node: &Node) -> Option<&Node> {
        node.as_mapping()?
            .iter()
            .find(|(key, _)| key.text() == Some(self))
            .map(|(_, value)| value)
    }
    fn index_into_mut(self, node: &mut Node) -> Option<&mut Node> {
        node.as_mapping_mut()?
            .iter_mut()
            .find(|(key, _)| key.text() == Some(self))
            .map(|(_, value)| value)
    }
}

impl sealed::Sealed for &String {}
impl NodeIndex for &String {
    fn index_into(self, node: &Node) -> Option<&Node> {
        self.as_str().index_into(node)
    }
    fn index_into_mut(self, node: &mut Node) -> Option<&mut Node> {
        self.as_str().index_into_mut(node)
    }
}

/// The schema a tag of the YAML repository is read by: its own type set, so
/// `!!int 5` works under the failsafe schema too.
fn tag_schema(schema: Schema) -> Schema {
    match schema {
        Schema::Yaml11 => Schema::Yaml11,
        _ => Schema::Core,
    }
}

/// `!!name` for a tag of the YAML repository, the tag itself for another.
pub(crate) fn short_tag(tag: &str) -> String {
    tag.strip_prefix("tag:yaml.org,2002:")
        .map_or_else(|| tag.to_owned(), |name| format!("!!{name}"))
}

/// Whether a character may stand unescaped in a YAML stream and is not a line
/// break or a tab.
fn is_ordinary(c: char) -> bool {
    !c.is_control()
        && !matches!(
            c,
            '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}'
        )
}

/// Whether text can be written plain and read back as the same string.
fn is_plain_safe(text: &str) -> bool {
    let Some(first) = text.chars().next() else {
        return false;
    };
    is_always_string(text)
        && !"-?:,[]{}#&*!|>'\"%@` ".contains(first)
        && !text.starts_with("...")
        && !text.ends_with([' ', ':'])
        && !text.contains(": ")
        && !text.contains(" #")
        && !text.contains([',', '[', ']', '{', '}'])
        && text.chars().all(is_ordinary)
}

/// Whether text of several lines can be written as a `|` block unchanged.
fn is_literal_safe(text: &str) -> bool {
    text.contains('\n')
        && !text.starts_with([' ', '\n'])
        && text.chars().all(|c| c == '\n' || is_ordinary(c))
        && text.split('\n').all(|line| !line.ends_with(' '))
}

/// The style a string is written in.
pub(crate) fn string_style(text: &str) -> Style {
    if is_plain_safe(text) {
        Style::Plain
    } else if is_literal_safe(text) {
        Style::Literal
    } else {
        Style::DoubleQuoted
    }
}

macro_rules! plain_from {
    ($($type:ty),+) => {$(
        impl From<$type> for Node {
            fn from(value: $type) -> Node {
                Node::scalar(value.to_string())
            }
        }
    )+};
}

plain_from!(
    bool, i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, usize
);

/// The text of a float that the schemas of YAML 1.2 and 1.1 read as a float.
pub(crate) fn float_text(value: f64) -> String {
    if value.is_nan() {
        return ".nan".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { ".inf" } else { "-.inf" }.into();
    }
    let text = format!("{value:?}");
    match text.split_once('e') {
        // YAML 1.1 wants a point and a signed exponent: 1.0e+20.
        Some((mantissa, exponent)) => {
            let point = if mantissa.contains('.') { "" } else { ".0" };
            let sign = if exponent.starts_with('-') { "" } else { "+" };
            format!("{mantissa}{point}e{sign}{exponent}")
        }
        None => text,
    }
}

impl From<f64> for Node {
    fn from(value: f64) -> Node {
        Node::scalar(float_text(value))
    }
}

impl From<f32> for Node {
    fn from(value: f32) -> Node {
        Node::from(f64::from(value))
    }
}

impl From<&str> for Node {
    fn from(text: &str) -> Node {
        Node::string(text)
    }
}

impl From<String> for Node {
    fn from(text: String) -> Node {
        Node::string(text)
    }
}

impl From<Vec<Node>> for Node {
    fn from(items: Vec<Node>) -> Node {
        Node::sequence(items)
    }
}

/// `None` is the null node.
impl<T: Into<Node>> From<Option<T>> for Node {
    fn from(value: Option<T>) -> Node {
        value.map_or_else(Node::null, Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_stays_small() {
        assert!(
            std::mem::size_of::<Node>() <= 80,
            "{}",
            std::mem::size_of::<Node>()
        );
    }

    #[test]
    fn typed_access_follows_the_core_schema() {
        assert!(Node::default().is_null());
        assert!(Node::null().is_null());
        assert!(Node::from(None::<i32>).is_null());
        assert_eq!(Node::from(Some(true)).as_bool(), Some(true));
        assert_eq!(Node::from(-5).as_i64(), Some(-5));
        assert_eq!(Node::from(-5).as_u64(), None);
        assert_eq!(Node::from(u64::MAX).as_u64(), Some(u64::MAX));
        assert_eq!(Node::from(u64::MAX).as_i64(), None);
        assert_eq!(Node::from(1.5_f32).as_f64(), Some(1.5));
        assert_eq!(Node::from(3).as_f64(), Some(3.0));
        assert_eq!(Node::from("3").as_i64(), None);
        assert_eq!(Node::from("3").as_str(), Some("3"));
        assert_eq!(Node::from(String::from("x")).as_str(), Some("x"));
        assert_eq!(Node::from(3).as_str(), None);
        assert_eq!(Node::from(3).text(), Some("3"));
        let list = Node::from(vec![Node::from(1)]);
        assert_eq!(list.as_bool(), None);
        assert_eq!(list.as_str(), None);
        assert_eq!(list.as_f64(), None);
        assert_eq!(list.text(), None);
        assert!(!list.is_null());
        assert!(list.resolve(Schema::Core).is_err());
    }

    #[test]
    fn floats_are_floats_in_both_versions_of_yaml() {
        for value in [
            0.0,
            -0.0,
            1.0,
            1e20,
            1e300,
            -2.5e-12,
            f64::MAX,
            f64::MIN_POSITIVE,
        ] {
            let text = float_text(value);
            for schema in [Schema::Core, Schema::Yaml11] {
                assert_eq!(resolve_plain(schema, &text), Scalar::Float(value), "{text}");
            }
        }
        assert_eq!(float_text(f64::INFINITY), ".inf");
        assert_eq!(float_text(f64::NEG_INFINITY), "-.inf");
        assert_eq!(float_text(f64::NAN), ".nan");
    }

    #[test]
    fn strings_are_quoted_when_plain_would_mean_something_else() {
        for text in ["a", "hello world", "a:b", "a#b", "é"] {
            assert_eq!(string_style(text), Style::Plain, "{text:?}");
        }
        for text in [
            "", "1", "true", "yes", "null", "~", "1:30", "- a", " a", "a ", "a: b", "a #b", "a:",
            "[a]", "a,b", "<<", "=", "...", "a\tb", "a\rb", "\u{1}", "\u{2028}", "\nfoo", "a \nb",
        ] {
            assert_eq!(string_style(text), Style::DoubleQuoted, "{text:?}");
        }
        assert_eq!(string_style("one\ntwo\n"), Style::Literal);
    }

    #[test]
    fn equality_is_of_data() {
        let mut quoted = Node::scalar("a");
        quoted.set_style(Style::SingleQuoted);
        assert_eq!(quoted, Node::scalar("a"));
        // Where quotes change the meaning, they count.
        for text in ["1", "", "<<", "~"] {
            let mut quoted = Node::scalar(text);
            quoted.set_style(Style::SingleQuoted);
            assert_ne!(quoted, Node::scalar(text), "{text:?}");
        }
        let mut other = quoted.clone();
        other.set_style(Style::Literal);
        other.comments_mut().top = Some("c".into());
        assert_eq!(quoted, other);
        let mut flow = Node::sequence([]);
        flow.set_style(Style::Flow);
        assert_eq!(flow, Node::sequence([]));
        let mut tagged = flow.clone();
        tagged.set_tag(Some("!t"));
        assert_ne!(tagged, flow);
        let mut anchored = flow.clone();
        anchored.set_anchor(Some("a"));
        assert_ne!(anchored, flow);
    }

    #[test]
    fn gets_and_points() {
        let mut node = Node::mapping([(
            Node::from("a/b~c"),
            Node::sequence([Node::from(1), Node::from(2)]),
        )]);
        assert_eq!(node.pointer("/a~1b~0c/1"), Some(&Node::from(2)));
        assert_eq!(node.pointer(""), Some(&node));
        assert_eq!(node.pointer("a"), None);
        assert_eq!(node.pointer("/a~1b~0c/01"), None);
        assert_eq!(node.pointer("/a~1b~0c/x"), None);
        assert_eq!(node.pointer("/missing"), None);
        assert_eq!(node.pointer("/a~1b~0c/1/2"), None);
        let key = String::from("a/b~c");
        assert_eq!(
            node.get(&key).and_then(|list| list.get(0)),
            Some(&Node::from(1))
        );
        assert_eq!(node.get(0), None);
        *node.pointer_mut("/a~1b~0c/0").unwrap() = Node::from(9);
        node.get_mut(&key)
            .unwrap()
            .get_mut(1_usize)
            .unwrap()
            .set_tag(Some("!t"));
        assert_eq!(node.pointer("/a~1b~0c/0"), Some(&Node::from(9)));
        assert!(node.pointer_mut("/a~1b~0c/9").is_none());
        assert!(node.pointer_mut("x").is_none());
        assert!(node.get_mut(1_usize).is_none());
        assert!(node.get_mut("zz").is_none());
    }

    #[test]
    fn tags_decide_the_type() {
        let tagged = |text: &str, tag: &str| {
            let mut node = Node::scalar(text);
            node.set_tag(Some(&format!("tag:yaml.org,2002:{tag}")));
            node
        };
        assert_eq!(
            tagged("5", "str").resolve(Schema::Core).unwrap(),
            Scalar::Str("5")
        );
        assert_eq!(
            tagged("5", "int").resolve(Schema::Failsafe).unwrap(),
            Scalar::Int(5)
        );
        assert_eq!(
            tagged("5", "float").resolve(Schema::Core).unwrap(),
            Scalar::Float(5.0)
        );
        assert_eq!(
            tagged("5.5", "float").resolve(Schema::Core).unwrap(),
            Scalar::Float(5.5)
        );
        assert_eq!(
            tagged("yes", "bool").resolve(Schema::Yaml11).unwrap(),
            Scalar::Bool(true)
        );
        assert_eq!(
            tagged("~", "null").resolve(Schema::Json).unwrap(),
            Scalar::Null
        );
        for (text, tag) in [("x", "int"), ("yes", "bool"), ("1", "null"), ("x", "float")] {
            let error = tagged(text, tag).resolve(Schema::Core).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Tag, "{error}");
            assert!(error.message().contains(&format!("!!{tag}")), "{error}");
        }
        let mut custom = Node::scalar("5");
        custom.set_tag(Some("!mine"));
        assert_eq!(custom.resolve(Schema::Core).unwrap(), Scalar::Int(5));
        custom.set_style(Style::DoubleQuoted);
        assert_eq!(custom.resolve(Schema::Core).unwrap(), Scalar::Str("5"));
        custom.set_tag(Some("!"));
        custom.set_style(Style::Plain);
        assert_eq!(custom.resolve(Schema::Core).unwrap(), Scalar::Str("5"));
    }
}
