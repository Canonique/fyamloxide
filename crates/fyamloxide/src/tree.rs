// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! Builds the tree of a document from the events of the parser, and keeps the
//! limits on what is written. Pure Rust, so that miri can run it.

use std::sync::Arc;

use crate::error::{Error, ErrorKind, Position, Result, Span};
use crate::node::{Comments, Content, Node, Style};
use crate::options::Limits;

/// One event of the parser, with its text copied out of libfyaml.
#[derive(Debug, Default)]
pub(crate) struct Event {
    pub(crate) kind: EventKind,
    pub(crate) anchor: Option<String>,
    pub(crate) tag: Option<String>,
    pub(crate) comments: Comments,
    pub(crate) span: Option<Span>,
}

#[derive(Debug, Default)]
pub(crate) enum EventKind {
    #[default]
    DocumentStart,
    DocumentEnd,
    SequenceStart(Style),
    MappingStart(Style),
    /// The end of the innermost sequence or mapping.
    End,
    Scalar(String, Style),
    Alias(String),
}

/// A collection that is being read.
struct Open {
    node: Node,
    /// The key that waits for its value.
    key: Option<Node>,
}

/// Builds documents, one at a time, from the events of a stream.
pub(crate) struct Builder {
    limits: Limits,
    documents: usize,
    nodes: usize,
    stack: Vec<Open>,
    root: Option<Node>,
    comments: Comments,
}

/// Two comments as one, on two lines.
fn join(first: Option<String>, second: Option<String>) -> Option<String> {
    match (first, second) {
        (Some(first), Some(second)) => Some(format!("{first}\n{second}")),
        (first, second) => first.or(second),
    }
}

fn limit(message: String, at: Option<Position>) -> Error {
    Error::new(ErrorKind::Limit, message, at)
}

impl Builder {
    pub(crate) fn new(limits: Limits) -> Builder {
        Builder {
            limits,
            documents: 0,
            nodes: 0,
            stack: Vec::new(),
            root: None,
            comments: Comments::default(),
        }
    }

    /// Takes one event; returns the root of a document when it is complete.
    pub(crate) fn push(&mut self, event: Event) -> Result<Option<Node>> {
        let at = event.span.map(|span| span.start);
        match event.kind {
            EventKind::DocumentStart => {
                if self.documents >= self.limits.max_documents {
                    let message = format!(
                        "the stream has more than {} documents",
                        self.limits.max_documents
                    );
                    return Err(limit(message, at));
                }
                self.documents += 1;
                self.stack.clear();
                self.root = None;
                self.comments = event.comments;
            }
            EventKind::DocumentEnd => {
                let mut root = self.root.take().unwrap_or_else(|| Node::scalar(""));
                let mut ends = event.comments;
                let above = std::mem::take(&mut self.comments);
                let above = join(above.top, above.right);
                let below = join(join(ends.top.take(), ends.right.take()), ends.bottom.take());
                if above.is_some() || below.is_some() {
                    let comments = root.comments_mut();
                    comments.top = join(above, comments.top.take());
                    comments.bottom = join(comments.bottom.take(), below);
                }
                return Ok(Some(root));
            }
            EventKind::SequenceStart(style) => {
                self.open(Content::Sequence(Vec::new()), style, event, at)?;
            }
            EventKind::MappingStart(style) => {
                self.open(Content::Mapping(Vec::new()), style, event, at)?;
            }
            EventKind::End => {
                if let Some(open) = self.stack.pop() {
                    let node = close(open.node, event.span, event.comments);
                    self.add(node);
                }
            }
            EventKind::Scalar(text, style) => {
                self.count(at)?;
                let node = Node::with_content(Content::Scalar(text), style);
                self.add(decorate(
                    node,
                    event.anchor.as_deref(),
                    event.tag.as_deref(),
                    event.comments,
                    event.span,
                ));
            }
            EventKind::Alias(name) => {
                self.count(at)?;
                let node = Node::alias(name);
                self.add(decorate(
                    node,
                    event.anchor.as_deref(),
                    event.tag.as_deref(),
                    event.comments,
                    event.span,
                ));
            }
        }
        Ok(None)
    }

    fn count(&mut self, at: Option<Position>) -> Result<()> {
        if self.nodes >= self.limits.max_nodes {
            let message = format!("the input has more than {} nodes", self.limits.max_nodes);
            return Err(limit(message, at));
        }
        self.nodes += 1;
        Ok(())
    }

    fn open(
        &mut self,
        content: Content,
        style: Style,
        event: Event,
        at: Option<Position>,
    ) -> Result<()> {
        if self.stack.len() >= self.limits.depth() {
            let message = format!(
                "the document nests deeper than {} levels",
                self.limits.depth()
            );
            return Err(limit(message, at));
        }
        self.count(at)?;
        let node = Node::with_content(content, style);
        let node = decorate(
            node,
            event.anchor.as_deref(),
            event.tag.as_deref(),
            event.comments,
            event.span,
        );
        self.stack.push(Open { node, key: None });
        Ok(())
    }

    fn add(&mut self, node: Node) {
        let Some(open) = self.stack.last_mut() else {
            self.root = Some(node);
            return;
        };
        if let Some(items) = open.node.as_sequence_mut() {
            items.push(node);
        } else if let Some(key) = open.key.take() {
            if let Some(entries) = open.node.as_mapping_mut() {
                entries.push((key, node));
            }
        } else {
            open.key = Some(node);
        }
    }
}

fn decorate(
    mut node: Node,
    anchor: Option<&str>,
    tag: Option<&str>,
    comments: Comments,
    span: Option<Span>,
) -> Node {
    node.set_anchor(anchor);
    node.set_tag(tag);
    node.set_span(span);
    if !comments.is_empty() {
        *node.comments_mut() = comments;
    }
    node
}

/// Finishes a collection with what the event of its end says.
fn close(mut node: Node, end: Option<Span>, comments: Comments) -> Node {
    if let Some(mut span) = node.span() {
        // The end of a block collection is where the next token starts; the
        // end of its last node is where the collection really ends.
        let last = match node.content() {
            _ if node.style() == Style::Flow => None,
            Content::Sequence(items) => items.last(),
            Content::Mapping(entries) => entries.last().map(|(_, value)| value),
            _ => None,
        };
        if let Some(end) = last
            .and_then(Node::span)
            .map(|span| span.end)
            .or(end.map(|s| s.end))
        {
            span.end = end;
            node.set_span(Some(span));
        }
    }
    if !comments.is_empty() {
        let mine = node.comments_mut();
        mine.right = join(mine.right.take(), comments.right);
        mine.bottom = join(mine.bottom.take(), join(comments.top, comments.bottom));
    }
    node
}

/// Gives an error of a document the name of its input.
pub(crate) fn named<T>(result: Result<T>, name: Option<&Arc<str>>) -> Result<T> {
    result.map_err(|error| error.in_file(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: EventKind) -> Event {
        Event {
            kind,
            ..Event::default()
        }
    }

    fn commented(kind: EventKind, top: &str, right: &str, bottom: &str) -> Event {
        let some = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        Event {
            kind,
            comments: Comments {
                top: some(top),
                right: some(right),
                bottom: some(bottom),
            },
            ..Event::default()
        }
    }

    fn scalar(text: &str) -> Event {
        event(EventKind::Scalar(text.into(), Style::Plain))
    }

    #[allow(clippy::unnecessary_wraps, reason = "the events take an `Option`")]
    fn at(line: usize, from: usize, to: usize) -> Option<Span> {
        let position = |column| Position {
            line,
            column,
            offset: column - 1,
        };
        Some(Span {
            start: position(from),
            end: position(to),
        })
    }

    fn run(builder: &mut Builder, events: Vec<Event>) -> Result<Vec<Node>> {
        let mut roots = Vec::new();
        for event in events {
            roots.extend(builder.push(event)?);
        }
        Ok(roots)
    }

    #[test]
    fn builds_the_tree_of_each_document() {
        let mut builder = Builder::new(Limits::default());
        let roots = run(
            &mut builder,
            vec![
                commented(EventKind::DocumentStart, "start", "", ""),
                Event {
                    kind: EventKind::MappingStart(Style::Block),
                    span: at(1, 1, 1),
                    anchor: Some("m".into()),
                    tag: Some("!t".into()),
                    ..Event::default()
                },
                scalar("a"),
                event(EventKind::SequenceStart(Style::Flow)),
                event(EventKind::Alias("x".into())),
                commented(EventKind::End, "before", "after", "below"),
                Event {
                    kind: EventKind::End,
                    span: at(1, 9, 9),
                    ..Event::default()
                },
                commented(EventKind::DocumentEnd, "end", "", ""),
                event(EventKind::DocumentStart),
                event(EventKind::DocumentEnd),
            ],
        )
        .unwrap();
        assert_eq!(roots.len(), 2);
        let mut list = Node::sequence([Node::alias("x")]);
        list.set_style(Style::Flow);
        let mut expected = Node::mapping([(Node::scalar("a"), list)]);
        expected.set_anchor(Some("m"));
        expected.set_tag(Some("!t"));
        assert_eq!(roots[0], expected);
        assert_eq!(roots[0].comments().top.as_deref(), Some("start"));
        assert_eq!(roots[0].comments().bottom.as_deref(), Some("end"));
        let inner = roots[0].get("a").unwrap();
        assert_eq!(inner.comments().right.as_deref(), Some("after"));
        assert_eq!(inner.comments().bottom.as_deref(), Some("before\nbelow"));
        assert_eq!(roots[0].span().unwrap().end.column, 9);
        assert_eq!(roots[1], Node::scalar(""));
    }

    #[test]
    fn a_block_collection_ends_where_its_last_node_does() {
        let mut builder = Builder::new(Limits::default());
        let placed = |kind, span| Event {
            kind,
            span,
            ..Event::default()
        };
        let roots = run(
            &mut builder,
            vec![
                event(EventKind::DocumentStart),
                placed(EventKind::SequenceStart(Style::Block), at(1, 1, 1)),
                placed(EventKind::Scalar("a".into(), Style::Plain), at(1, 3, 4)),
                placed(EventKind::End, at(2, 1, 1)),
                event(EventKind::DocumentEnd),
            ],
        )
        .unwrap();
        assert_eq!(roots[0].span().unwrap().end.column, 4);
    }

    #[test]
    fn keeps_the_limits() {
        let mut limits = Limits {
            max_depth: 2,
            max_nodes: 4,
            max_documents: 1,
            ..Limits::default()
        };
        let open = || event(EventKind::SequenceStart(Style::Flow));
        let start = || event(EventKind::DocumentStart);
        let mut builder = Builder::new(limits);
        let error = run(&mut builder, vec![start(), open(), open(), open()]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Limit);
        assert!(error.message().contains("deeper than 2"));
        let mut builder = Builder::new(limits);
        let events = vec![
            start(),
            open(),
            scalar("1"),
            scalar("2"),
            scalar("3"),
            scalar("4"),
        ];
        assert!(
            run(&mut builder, events)
                .unwrap_err()
                .message()
                .contains("4 nodes")
        );
        let mut builder = Builder::new(limits);
        let events = vec![
            start(),
            open(),
            scalar("1"),
            scalar("2"),
            scalar("3"),
            open(),
        ];
        assert!(run(&mut builder, events).is_err());
        let mut builder = Builder::new(limits);
        let events = vec![start(), open(), scalar("1"), scalar("2"), scalar("3")];
        assert!(run(&mut builder, events).is_ok());
        assert!(builder.push(event(EventKind::Alias("a".into()))).is_err());
        let mut builder = Builder::new(limits);
        let events = vec![start(), event(EventKind::DocumentEnd), start()];
        assert!(
            run(&mut builder, events)
                .unwrap_err()
                .message()
                .contains("documents")
        );
        limits.max_depth = usize::MAX;
        assert_eq!(limits.depth(), 512);
    }

    #[test]
    fn a_stray_end_is_ignored() {
        let mut builder = Builder::new(Limits::default());
        assert!(builder.push(event(EventKind::End)).unwrap().is_none());
        let error = named::<()>(Err(limit("x".into(), None)), Some(&"f".into())).unwrap_err();
        assert_eq!(error.file(), Some("f"));
    }
}
