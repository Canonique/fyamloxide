// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! Aliases, merge keys, duplicate keys and tags: what can only be checked with
//! the whole document. Pure Rust, so that miri can run it.
//!
//! Aliases are never expanded to check them. Each anchored node has its size
//! counted once, so a document that would expand into gigabytes is refused
//! after one walk over what is written.

use std::collections::{HashMap, HashSet};

use crate::error::{Error, ErrorKind, Position, Result};
use crate::node::{Content, Node, short_tag};
use crate::options::ParseOptions;
use crate::schema::Scalar;

const MERGE_TAG: &str = "tag:yaml.org,2002:merge";

/// What the aliases of a stream have added so far.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Budget {
    nodes: usize,
    bytes: usize,
}

/// How large a node is with its aliases followed.
#[derive(Debug, Default, Clone, Copy)]
struct Size {
    nodes: usize,
    bytes: usize,
    /// The levels of collections in it: 0 for a scalar.
    height: usize,
}

impl Size {
    fn add(&mut self, other: Size) {
        self.nodes = self.nodes.saturating_add(other.nodes);
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.height = self.height.max(other.height + 1);
    }
}

/// A checked document: every alias has its node, and following them is bounded
/// by the limits.
pub(crate) struct Analysis<'a, 'o> {
    options: &'o ParseOptions,
    targets: HashMap<*const Node, &'a Node>,
}

/// The nodes of the anchors seen so far, with their size once it is known.
type Anchors<'a> = HashMap<&'a str, (&'a Node, Option<Size>)>;

struct Walk<'a, 'o, 'b> {
    analysis: Analysis<'a, 'o>,
    anchors: Anchors<'a>,
    budget: &'b mut Budget,
}

fn error(kind: ErrorKind, message: impl Into<String>, node: &Node) -> Error {
    Error::new(kind, message, node.position())
}

/// The first line of a node, for messages about an earlier one.
fn line_of(position: Option<Position>) -> String {
    position.map_or_else(String::new, |at| format!(", first on line {}", at.line))
}

impl<'a, 'o> Analysis<'a, 'o> {
    /// Checks a document. `budget` is what the aliases of the whole stream may
    /// still add.
    pub(crate) fn new(
        root: &'a Node,
        options: &'o ParseOptions,
        budget: &mut Budget,
    ) -> Result<Analysis<'a, 'o>> {
        let analysis = Analysis {
            options,
            targets: HashMap::new(),
        };
        let mut walk = Walk {
            analysis,
            anchors: HashMap::new(),
            budget,
        };
        walk.node(root, 0)?;
        Ok(walk.analysis)
    }

    #[cfg(feature = "serde")]
    pub(crate) fn options(&self) -> &'o ParseOptions {
        self.options
    }

    /// The node an alias stands for; `node` itself when it is not an alias.
    pub(crate) fn follow(&self, node: &'a Node) -> &'a Node {
        self.targets
            .get(&std::ptr::from_ref(node))
            .copied()
            .unwrap_or(node)
    }

    fn is_merge_key(&self, key: &'a Node) -> bool {
        self.options.merge_keys
            && match (self.follow(key).content(), key.tag()) {
                (Content::Scalar(text), None) => text == "<<" && key.is_plain(),
                (Content::Scalar(_), Some(tag)) => tag == MERGE_TAG,
                _ => false,
            }
    }

    /// The entries of a mapping as they count: its own, and where it has a
    /// merge key those of the merged mappings whose keys it does not have.
    pub(crate) fn entries(&self, node: &'a Node) -> Result<Vec<(&'a Node, &'a Node)>> {
        let Some(written) = node.as_mapping() else {
            return Ok(Vec::new());
        };
        if !written.iter().any(|(key, _)| self.is_merge_key(key)) {
            return Ok(written.iter().map(|(key, value)| (key, value)).collect());
        }
        let mut seen = HashSet::new();
        for (key, _) in written.iter().filter(|(key, _)| !self.is_merge_key(key)) {
            seen.insert(self.canonical(key)?);
        }
        let mut entries = Vec::new();
        for (key, value) in written {
            if !self.is_merge_key(key) {
                entries.push((key, value));
                continue;
            }
            let value = self.follow(value);
            let sources = value
                .as_sequence()
                .map_or_else(|| vec![value], |items| items.iter().collect());
            for source in sources {
                for (key, value) in self.entries(self.follow(source))? {
                    if seen.insert(self.canonical(key)?) {
                        entries.push((key, value));
                    }
                }
            }
        }
        Ok(entries)
    }

    /// The bytes that are equal for two keys exactly when their values are.
    fn canonical(&self, node: &'a Node) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.encode(node, &mut bytes)?;
        Ok(bytes)
    }

    fn encode(&self, node: &'a Node, out: &mut Vec<u8>) -> Result<()> {
        fn part(out: &mut Vec<u8>, kind: u8, bytes: &[u8]) {
            out.push(kind);
            out.extend_from_slice(&bytes.len().to_le_bytes());
            out.extend_from_slice(bytes);
        }
        let node = self.follow(node);
        if let Some(tag) = node.tag() {
            if !is_core_tag(tag) {
                part(out, b't', tag.as_bytes());
            }
        }
        match node.content() {
            Content::Scalar(_) => match node.resolve(self.options.schema)? {
                Scalar::Null => part(out, b'n', b""),
                Scalar::Bool(value) => part(out, b'b', &[u8::from(value)]),
                Scalar::Int(value) => part(out, b'i', &value.to_le_bytes()),
                Scalar::Float(value) => {
                    // Every NaN is one key, and so are 0.0 and -0.0.
                    let value = if value.is_nan() {
                        f64::NAN
                    } else if value == 0.0 {
                        0.0
                    } else {
                        value
                    };
                    part(out, b'f', &value.to_bits().to_le_bytes());
                }
                Scalar::Str(value) => part(out, b's', value.as_bytes()),
            },
            Content::Sequence(items) => {
                out.push(b'[');
                for item in items {
                    self.encode(item, out)?;
                }
                out.push(b']');
            }
            Content::Mapping(written) => {
                let mut entries = written
                    .iter()
                    .map(|(key, value)| {
                        let mut entry = self.canonical(key)?;
                        self.encode(value, &mut entry)?;
                        Ok(entry)
                    })
                    .collect::<Result<Vec<_>>>()?;
                entries.sort_unstable();
                out.push(b'{');
                for entry in entries {
                    part(out, b'e', &entry);
                }
                out.push(b'}');
            }
            Content::Alias(name) => {
                return Err(error(
                    ErrorKind::Alias,
                    format!("*{name} is not resolved"),
                    node,
                ));
            }
        }
        Ok(())
    }
}

/// Whether a tag is one of the types of the YAML repository that this crate
/// reads, or the non-specific `!`.
pub(crate) fn is_core_tag(tag: &str) -> bool {
    tag == "!"
        || tag.strip_prefix("tag:yaml.org,2002:").is_some_and(|name| {
            matches!(
                name,
                "null" | "bool" | "int" | "float" | "str" | "seq" | "map"
            )
        })
}

/// Whether a tag of the core schema can be on this kind of node; other tags
/// can be on any.
pub(crate) fn tag_fits(tag: &str, node: &Node) -> bool {
    match tag {
        "tag:yaml.org,2002:seq" => matches!(node.content(), Content::Sequence(_)),
        "tag:yaml.org,2002:map" => matches!(node.content(), Content::Mapping(_)),
        "!" => true,
        _ if is_core_tag(tag) => matches!(node.content(), Content::Scalar(_)),
        _ => true,
    }
}

impl<'a> Walk<'a, '_, '_> {
    fn node(&mut self, node: &'a Node, depth: usize) -> Result<Size> {
        self.tag(node)?;
        if let Content::Alias(name) = node.content() {
            return self.alias(node, name, depth);
        }
        let anchor = node.anchor();
        if let Some(name) = anchor {
            self.anchors.insert(name, (node, None));
        }
        let mut size = Size {
            nodes: 1,
            bytes: node.text().map_or(0, str::len),
            height: 0,
        };
        match node.content() {
            Content::Scalar(_) => {
                if node.tag().is_some() {
                    node.resolve(self.analysis.options.schema)?;
                }
            }
            Content::Sequence(items) => {
                let inner = self.enter(node, depth)?;
                size.height = 1;
                for item in items {
                    size.add(self.node(item, inner)?);
                }
            }
            Content::Mapping(entries) => {
                let inner = self.enter(node, depth)?;
                size.height = 1;
                for (key, value) in entries {
                    size.add(self.node(key, inner)?);
                    size.add(self.node(value, inner)?);
                }
                self.keys(entries)?;
            }
            Content::Alias(_) => {}
        }
        if let Some(name) = anchor {
            // An anchor of the same name inside this node replaces it.
            if let Some(entry) = self.anchors.get_mut(name) {
                if std::ptr::eq(entry.0, node) {
                    entry.1 = Some(size);
                }
            }
        }
        Ok(size)
    }

    fn enter(&self, node: &Node, depth: usize) -> Result<usize> {
        let limit = self.analysis.options.limits.depth();
        if depth >= limit {
            let message = format!("the document nests deeper than {limit} levels");
            return Err(error(ErrorKind::Limit, message, node));
        }
        Ok(depth + 1)
    }

    fn tag(&self, node: &Node) -> Result<()> {
        let Some(tag) = node.tag() else {
            return Ok(());
        };
        let kind = match tag {
            _ if is_core_tag(tag) => tag_fits(tag, node),
            MERGE_TAG if self.analysis.options.merge_keys => true,
            _ if !self.analysis.options.custom_tags => {
                let message = format!("the tag {} is not allowed", short_tag(tag));
                return Err(error(ErrorKind::Tag, message, node));
            }
            _ => true,
        };
        if kind {
            return Ok(());
        }
        let message = format!(
            "the tag {} does not fit {}",
            short_tag(tag),
            node.kind_name()
        );
        Err(error(ErrorKind::Tag, message, node))
    }

    fn alias(&mut self, node: &'a Node, name: &str, depth: usize) -> Result<Size> {
        let fail = |message: String| Err(error(ErrorKind::Alias, message, node));
        if !self.analysis.options.aliases {
            return fail(format!("aliases are not allowed, found *{name}"));
        }
        if node.anchor().is_some() || node.tag().is_some() {
            return fail(format!("the alias *{name} has an anchor or a tag"));
        }
        let Some(&(target, size)) = self.anchors.get(name) else {
            return fail(format!("the alias *{name} names no anchor before it"));
        };
        let Some(size) = size else {
            return fail(format!("the alias *{name} is inside the node it names"));
        };
        let limits = &self.analysis.options.limits;
        // The alias itself is already counted as a node of the input.
        self.budget.nodes = self.budget.nodes.saturating_add(size.nodes - 1);
        self.budget.bytes = self.budget.bytes.saturating_add(size.bytes);
        let message = if self.budget.nodes > limits.max_alias_nodes {
            Some(format!(
                "aliases add more than {} nodes",
                limits.max_alias_nodes
            ))
        } else if self.budget.bytes > limits.max_alias_bytes {
            Some(format!(
                "aliases add more than {} bytes",
                limits.max_alias_bytes
            ))
        } else if depth + size.height > limits.depth() {
            let limit = limits.depth();
            Some(format!(
                "aliases nest the document deeper than {limit} levels"
            ))
        } else {
            None
        };
        if let Some(message) = message {
            return Err(error(ErrorKind::Limit, message, node));
        }
        self.analysis
            .targets
            .insert(std::ptr::from_ref(node), target);
        Ok(size)
    }

    /// Checks the keys of a mapping and the values of its merge keys.
    fn keys(&self, entries: &'a [(Node, Node)]) -> Result<()> {
        let analysis = &self.analysis;
        let mut seen: HashMap<Vec<u8>, &Node> = HashMap::new();
        for (key, value) in entries {
            if analysis.is_merge_key(key) {
                let value = analysis.follow(value);
                let sources = value
                    .as_sequence()
                    .map_or_else(|| vec![value], |items| items.iter().collect());
                for source in sources {
                    if analysis.follow(source).as_mapping().is_none() {
                        let message = "a merge key takes a mapping or a list of mappings";
                        return Err(error(ErrorKind::Merge, message, source));
                    }
                }
            }
            if analysis.options.duplicate_keys {
                continue;
            }
            if let Some(first) = seen.insert(analysis.canonical(key)?, key) {
                let text = key
                    .text()
                    .map_or_else(String::new, |text| format!(" `{text}`"));
                let message = format!("the key{text} is twice{}", line_of(first.position()));
                return Err(error(ErrorKind::DuplicateKey, message, key));
            }
        }
        Ok(())
    }
}

impl<'a> Analysis<'a, '_> {
    /// A copy of a node with its aliases replaced by what they name, merge
    /// keys applied and anchors removed.
    pub(crate) fn expand(&self, node: &'a Node) -> Result<Node> {
        let node = self.follow(node);
        let content = match node.content() {
            Content::Sequence(items) => Content::Sequence(
                items
                    .iter()
                    .map(|item| self.expand(item))
                    .collect::<Result<_>>()?,
            ),
            Content::Mapping(_) => Content::Mapping(
                self.entries(node)?
                    .into_iter()
                    .map(|(key, value)| Ok((self.expand(key)?, self.expand(value)?)))
                    .collect::<Result<_>>()?,
            ),
            other => other.clone(),
        };
        let mut copy = Node::with_content(content, node.style());
        copy.set_tag(node.tag());
        copy.set_span(node.span());
        if !node.comments().is_empty() {
            *copy.comments_mut() = node.comments().clone();
        }
        Ok(copy)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::assert_is_empty, reason = "tests read better so")]

    use super::*;

    fn anchored(mut node: Node, name: &str) -> Node {
        node.set_anchor(Some(name));
        node
    }

    fn tagged(mut node: Node, tag: &str) -> Node {
        node.set_tag(Some(tag));
        node
    }

    fn pair(key: &str, value: impl Into<Node>) -> (Node, Node) {
        (Node::scalar(key), value.into())
    }

    fn check(root: &Node, options: &ParseOptions) -> Result<()> {
        Analysis::new(root, options, &mut Budget::default()).map(|_| ())
    }

    fn kind(root: &Node, options: &ParseOptions) -> ErrorKind {
        check(root, options).unwrap_err().kind()
    }

    #[test]
    fn follows_aliases_to_the_last_anchor_before_them() {
        let root = Node::sequence([
            anchored(Node::scalar("1"), "a"),
            Node::alias("a"),
            anchored(
                Node::sequence([anchored(Node::scalar("2"), "a"), Node::alias("a")]),
                "a",
            ),
            Node::alias("a"),
        ]);
        let options = ParseOptions::new();
        let analysis = Analysis::new(&root, &options, &mut Budget::default()).unwrap();
        let expanded = analysis.expand(&root).unwrap();
        let inner = Node::sequence([Node::scalar("2"), Node::scalar("2")]);
        // The inner anchor comes after the outer one in the text.
        assert_eq!(
            expanded,
            Node::sequence([
                Node::scalar("1"),
                Node::scalar("1"),
                inner,
                Node::scalar("2")
            ])
        );
    }

    #[test]
    fn refuses_bad_aliases() {
        let options = ParseOptions::new();
        assert_eq!(kind(&Node::alias("a"), &options), ErrorKind::Alias);
        let recursive = anchored(Node::sequence([Node::alias("a")]), "a");
        assert_eq!(kind(&recursive, &options), ErrorKind::Alias);
        let pair = Node::sequence([anchored(Node::scalar("1"), "a"), Node::alias("a")]);
        assert!(check(&pair, &options).is_ok());
        assert_eq!(
            kind(&pair, &options.clone().aliases(false)),
            ErrorKind::Alias
        );
        let named = Node::sequence([
            anchored(Node::scalar("1"), "a"),
            anchored(Node::alias("a"), "b"),
        ]);
        assert_eq!(kind(&named, &options), ErrorKind::Alias);
    }

    fn laughs(levels: usize, width: usize) -> Node {
        let mut items = vec![anchored(Node::scalar("lol"), "l0")];
        for level in 1..=levels {
            let below = Node::alias(format!("l{}", level - 1));
            items.push(anchored(
                Node::sequence(vec![below; width]),
                &format!("l{level}"),
            ));
        }
        Node::sequence(items)
    }

    #[test]
    fn counts_what_aliases_add_without_adding_it() {
        let options = ParseOptions::new();
        // 10^30 nodes, more than fit in memory.
        let error = check(&laughs(30, 10), &options).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Limit);
        assert!(error.message().contains("nodes"), "{error}");
        // Sizes saturate instead of overflowing.
        let mut unbounded = options.clone();
        unbounded.limits.max_alias_nodes = usize::MAX;
        unbounded.limits.max_alias_bytes = usize::MAX;
        assert!(check(&laughs(30, 10), &unbounded).is_ok());
        let mut bytes = options.clone();
        bytes.limits.max_alias_bytes = 5;
        let error = check(&laughs(1, 3), &bytes).unwrap_err();
        assert!(error.message().contains("bytes"), "{error}");
        let mut shallow = options.clone();
        shallow.limits.max_depth = 4;
        let error = check(&laughs(5, 1), &shallow).unwrap_err();
        assert!(error.message().contains("aliases nest"), "{error}");
        let mut budget = Budget::default();
        let mut tight = options.clone();
        tight.limits.max_alias_nodes = 10;
        // Adds nine nodes: each of three aliases stands for four.
        let document = laughs(2, 3);
        assert!(Analysis::new(&document, &tight, &mut budget).is_ok());
        // The budget is of the whole stream.
        assert!(Analysis::new(&document, &tight, &mut budget).is_err());
    }

    #[test]
    fn refuses_trees_that_are_too_deep() {
        let mut deep = Node::scalar("x");
        for _ in 0..600 {
            deep = Node::sequence([deep]);
        }
        let mut options = ParseOptions::new();
        options.limits.max_depth = usize::MAX;
        assert_eq!(kind(&deep, &options), ErrorKind::Limit);
    }

    #[test]
    fn refuses_keys_that_are_the_same_value() {
        let options = ParseOptions::new();
        let twice = |first: Node, second: Node| {
            Node::mapping([(first, Node::null()), (second, Node::null())])
        };
        let same = [
            (Node::scalar("1"), Node::scalar("0x1")),
            (Node::scalar("0.0"), Node::scalar("-0.0")),
            (Node::scalar(".nan"), Node::scalar(".NaN")),
            (Node::scalar("~"), Node::scalar("null")),
            (Node::scalar("true"), Node::scalar("True")),
            (Node::string("a"), Node::scalar("a")),
            (
                tagged(Node::scalar("x"), "!t"),
                tagged(Node::scalar("x"), "!t"),
            ),
            (
                Node::mapping([pair("a", "1"), pair("b", "2")]),
                Node::mapping([pair("b", "2"), pair("a", "1")]),
            ),
            (
                Node::sequence([Node::scalar("1")]),
                Node::sequence([Node::scalar("1")]),
            ),
        ];
        for (first, second) in same {
            let root = twice(first.clone(), second);
            assert_eq!(kind(&root, &options), ErrorKind::DuplicateKey, "{first:?}");
            assert!(check(&root, &options.clone().duplicate_keys(true)).is_ok());
        }
        let different = [
            (Node::scalar("1"), Node::string("1")),
            (Node::scalar("x"), tagged(Node::scalar("x"), "!t")),
            (Node::scalar("1.5"), Node::scalar("2.5")),
            (
                Node::sequence([Node::sequence([]), Node::scalar("a")]),
                Node::sequence([Node::sequence([Node::scalar("a")])]),
            ),
        ];
        for (first, second) in different {
            assert!(
                check(&twice(first.clone(), second), &options).is_ok(),
                "{first:?}"
            );
        }
        let through_alias = Node::sequence([
            anchored(Node::scalar("k"), "k"),
            twice(Node::alias("k"), Node::scalar("k")),
        ]);
        assert_eq!(kind(&through_alias, &options), ErrorKind::DuplicateKey);
    }

    #[test]
    fn merges() {
        let base = anchored(Node::mapping([pair("a", "1"), pair("b", "2")]), "base");
        let other = anchored(Node::mapping([pair("b", "3"), pair("c", "4")]), "other");
        let merged = Node::mapping([
            pair("z", "0"),
            (
                Node::scalar("<<"),
                Node::sequence([Node::alias("base"), Node::alias("other")]),
            ),
            pair("a", "9"),
        ]);
        let root = Node::sequence([base, other, merged]);
        let options = ParseOptions::new().merge_keys(true);
        let analysis = Analysis::new(&root, &options, &mut Budget::default()).unwrap();
        let entries = analysis.entries(&root.as_sequence().unwrap()[2]).unwrap();
        let entries: Vec<_> = entries
            .iter()
            .map(|(key, value)| (key.text().unwrap(), value.text().unwrap()))
            .collect();
        assert_eq!(entries, [("z", "0"), ("b", "2"), ("c", "4"), ("a", "9")]);
        assert!(analysis.entries(&Node::null()).unwrap().is_empty());
        // Without the option, `<<` is an ordinary key.
        let plain = ParseOptions::new();
        let analysis = Analysis::new(&root, &plain, &mut Budget::default()).unwrap();
        assert_eq!(
            analysis
                .entries(&root.as_sequence().unwrap()[2])
                .unwrap()
                .len(),
            3
        );
        let bad = Node::mapping([(Node::scalar("<<"), Node::scalar("1"))]);
        assert_eq!(kind(&bad, &options), ErrorKind::Merge);
        let explicit = Node::mapping([(
            tagged(Node::string("<<"), MERGE_TAG),
            Node::mapping([pair("a", "1")]),
        )]);
        let analysis = Analysis::new(&explicit, &options, &mut Budget::default()).unwrap();
        assert_eq!(
            analysis.expand(&explicit).unwrap(),
            Node::mapping([pair("a", "1")])
        );
    }

    #[test]
    fn checks_tags() {
        let options = ParseOptions::new();
        let bad = [
            tagged(Node::scalar("x"), "tag:yaml.org,2002:seq"),
            tagged(Node::sequence([]), "tag:yaml.org,2002:map"),
            tagged(Node::sequence([]), "tag:yaml.org,2002:str"),
            tagged(Node::scalar("x"), "tag:yaml.org,2002:int"),
        ];
        for node in bad {
            assert_eq!(kind(&node, &options), ErrorKind::Tag, "{node:?}");
        }
        let custom = tagged(Node::sequence([]), "!point");
        assert!(check(&custom, &options).is_ok());
        let strict = options.clone().custom_tags(false);
        assert_eq!(kind(&custom, &strict), ErrorKind::Tag);
        assert!(check(&tagged(Node::scalar("x"), "!"), &strict).is_ok());
        assert!(check(&tagged(Node::mapping([]), "tag:yaml.org,2002:map"), &strict).is_ok());
        let timestamp = tagged(Node::scalar("x"), "tag:yaml.org,2002:timestamp");
        assert_eq!(kind(&timestamp, &strict), ErrorKind::Tag);
    }
}
