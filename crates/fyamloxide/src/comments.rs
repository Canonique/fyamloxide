// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! Puts the comments of a tree into the YAML written from it. Pure Rust, so
//! that miri can run it.
//!
//! libfyaml's emitter does not always write a comment where YAML allows one:
//! some of what it writes with comments does not read back. So it writes the
//! structure without them, the text is read again for the places of its nodes,
//! and each comment goes on a line of its own or at the end of a line, never
//! inside a scalar.

use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::error::{Error, ErrorKind, Result};
use crate::node::{Content, Node, Style};

/// Whether any node of a tree has a comment.
pub(crate) fn has_comments(node: &Node) -> bool {
    !node.comments().is_empty() || in_entries(node)
}

/// Whether a collection has comments between its brackets.
pub(crate) fn has_comments_inside(node: &Node) -> bool {
    node.comments().bottom.is_some() || in_entries(node)
}

fn in_entries(node: &Node) -> bool {
    match node.content() {
        Content::Sequence(items) => items.iter().any(has_comments),
        Content::Mapping(entries) => entries
            .iter()
            .any(|(key, value)| has_comments(key) || has_comments(value)),
        Content::Scalar(_) | Content::Alias(_) => false,
    }
}

fn mismatch() -> Error {
    let message = "libfyaml did not write the tree as it is, so its comments have no place";
    Error::new(ErrorKind::Emit, message, None)
}

/// Whether a character can be part of a comment: YAML allows no control
/// characters but the tab and the line breaks, and no byte order mark. U+0085 is
/// an ordinary character to YAML 1.2.
pub(crate) fn is_allowed(c: char) -> bool {
    matches!(c, '\n' | '\t' | '\u{85}')
        || (!c.is_control() && !matches!(c, '\u{feff}' | '\u{fffe}' | '\u{ffff}'))
}

/// A comment with `\n` as its only line break.
fn checked<'a>(text: &'a str, node: &Node) -> Result<Cow<'a, str>> {
    let text = if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    };
    if text.chars().all(is_allowed) {
        Ok(text)
    } else {
        let message = "a comment holds a control character";
        Err(Error::new(ErrorKind::Emit, message, node.position()))
    }
}

/// The lines of a comment, each with its `#`.
fn lines_of(comment: &str, indent: usize) -> impl Iterator<Item = String> {
    comment.split('\n').map(move |line| {
        let space = if line.is_empty() { "" } else { " " };
        format!("{:indent$}#{space}{line}", "")
    })
}

/// The text written from the tree, and the comments that go into it.
struct Page<'t> {
    text: &'t str,
    /// The offset of the start of each line.
    starts: Vec<usize>,
    /// The bytes of each scalar, from its first to after its last, and whether
    /// it is a block scalar.
    scalars: BTreeMap<usize, (usize, bool)>,
    /// The lines that go before a line, those that end a collection first.
    bottoms: BTreeMap<usize, Vec<String>>,
    tops: BTreeMap<usize, Vec<String>>,
    /// The comments that go at the end of a line.
    rights: BTreeMap<usize, Vec<String>>,
}

impl Page<'_> {
    fn line_of(&self, offset: usize) -> usize {
        self.starts.partition_point(|&start| start <= offset) - 1
    }

    /// The offset of the line break of a line, or of the end of the text.
    fn end_of(&self, line: usize) -> usize {
        self.starts
            .get(line + 1)
            .map_or(self.text.len(), |next| next - 1)
    }

    fn line(&self, line: usize) -> &str {
        self.text
            .get(self.starts[line]..self.end_of(line))
            .unwrap_or_default()
    }

    fn indent_of(&self, line: usize) -> usize {
        let line = self.line(line);
        line.len() - line.trim_start_matches(' ').len()
    }

    /// The scalar that `offset` is inside of, if any.
    fn inside(&self, offset: usize) -> Option<(usize, usize, bool)> {
        let (&start, &(end, block)) = self.scalars.range(..offset).next_back()?;
        (offset < end).then_some((start, end, block))
    }

    /// The last byte of what is from `start` to before `end`, line breaks aside.
    fn last_line(&self, start: usize, end: usize) -> usize {
        let written = self.text.as_bytes();
        let mut end = end.min(written.len());
        while end > start && matches!(written[end - 1], b'\n' | b' ') {
            end -= 1;
        }
        self.line_of(end.max(start + 1) - 1)
    }

    fn find_scalars(&mut self, node: &Node) {
        match node.content() {
            Content::Scalar(_) => {
                if let Some(span) = node.span() {
                    if span.end.offset > span.start.offset {
                        let block = matches!(node.style(), Style::Literal | Style::Folded);
                        // The span of a block scalar can end after the
                        // indentation of the next line, which is not a part
                        // of it.
                        let written = self.text.get(span.start.offset..span.end.offset);
                        let end = written.map_or(span.end.offset, |written| {
                            span.start.offset + written.trim_end_matches(' ').len()
                        });
                        self.scalars.insert(span.start.offset, (end, block));
                    }
                }
            }
            Content::Sequence(items) => items.iter().for_each(|item| self.find_scalars(item)),
            Content::Mapping(entries) => entries.iter().for_each(|(key, value)| {
                self.find_scalars(key);
                self.find_scalars(value);
            }),
            Content::Alias(_) => {}
        }
    }

    /// Records the comments of `node`, which was read back as `placed`.
    /// `key_line` is the line of the key that `node` is the value of.
    fn place(&mut self, node: &Node, placed: &Node, key_line: Option<usize>) -> Result<()> {
        let comments = node.comments();
        let length = self.text.len();
        let (start, end) = placed.span().map_or((length, length), |span| {
            (span.start.offset.min(length), span.end.offset.min(length))
        });
        if let Some(top) = &comments.top {
            let mut line = self.line_of(start);
            while let Some((scalar, ..)) = self.inside(self.starts[line]) {
                line = self.line_of(scalar);
            }
            let indent = self.indent_of(line);
            let top = checked(top, node)?;
            self.tops
                .entry(line)
                .or_default()
                .extend(lines_of(&top, indent));
        }
        match (node.content(), placed.content()) {
            (Content::Sequence(items), Content::Sequence(read)) if items.len() == read.len() => {
                for (item, read) in items.iter().zip(read) {
                    self.place(item, read, None)?;
                }
            }
            (Content::Mapping(entries), Content::Mapping(read)) if entries.len() == read.len() => {
                for ((key, value), (read_key, read_value)) in entries.iter().zip(read) {
                    self.place(key, read_key, None)?;
                    let line = read_key.span().map(|span| {
                        let end = span.end.offset.min(length);
                        self.last_line(span.start.offset.min(end), end)
                    });
                    self.place(value, read_value, line)?;
                }
            }
            (Content::Scalar(_), Content::Scalar(_)) | (Content::Alias(_), Content::Alias(_)) => {}
            _ => return Err(mismatch()),
        }
        if let Some(right) = &comments.right {
            let block_scalar = matches!(placed.style(), Style::Literal | Style::Folded);
            let line = if block_scalar {
                // On the line of its `|` or `>`.
                self.line_of(start)
            } else {
                let is_block = placed.style() == Style::Block;
                // A block collection has its comment after the key it is
                // the value of.
                let mut line = if is_block {
                    key_line.unwrap_or_else(|| self.line_of(start))
                } else {
                    self.last_line(start, end)
                };
                while let Some((scalar, scalar_end, block)) = self.inside(self.end_of(line)) {
                    // A block scalar takes a comment after its `|` or `>`.
                    let next = if block {
                        self.line_of(scalar)
                    } else {
                        self.last_line(0, scalar_end)
                    };
                    if next == line {
                        break;
                    }
                    line = next;
                }
                line
            };
            let right = checked(right, node)?.into_owned();
            self.rights.entry(line).or_default().push(right);
        }
        if let Some(bottom) = &comments.bottom {
            let bottom = checked(bottom, node)?;
            let last = self.last_line(start, end);
            let closes = placed.style() == Style::Flow
                && self.line(last).trim_start().starts_with([']', '}']);
            let (mut before, indent) = if closes {
                (last, self.indent_of(last) + 2)
            } else {
                let column = placed.position().map_or(0, |at| at.column - 1);
                let block = placed.style() == Style::Block;
                // Less than the content of a block scalar, or it would be a
                // part of it.
                let indent = if block {
                    column
                } else {
                    self.indent_of(self.line_of(start))
                };
                (last + 1, indent)
            };
            while before < self.starts.len() {
                let Some((_, scalar_end, _)) = self.inside(self.starts[before]) else {
                    break;
                };
                before = self.line_of(scalar_end.saturating_sub(1)) + 1;
            }
            self.bottoms
                .entry(before)
                .or_default()
                .extend(lines_of(&bottom, indent));
        }
        Ok(())
    }

    /// The text with the comments in it.
    fn print(&mut self) -> String {
        let mut out = String::new();
        let mut push = |line: &str| {
            out.push_str(line);
            out.push('\n');
        };
        for number in 0..=self.starts.len() {
            for lines in [self.bottoms.remove(&number), self.tops.remove(&number)] {
                lines.into_iter().flatten().for_each(|line| push(&line));
            }
            // The text ends with a line break, after which there is no line.
            if number >= self.starts.len() || self.starts[number] == self.text.len() {
                continue;
            }
            let mut rights = self.rights.remove(&number).unwrap_or_default();
            if rights.is_empty() {
                push(self.line(number));
                continue;
            }
            // Only one comment fits at the end of a line: that of the innermost
            // node stays there and the others go above. After the header of a
            // block scalar comes its content, so there the comment cannot go on
            // over several lines.
            let header = matches!(self.inside(self.end_of(number)), Some((.., true)));
            let last = rights.remove(0);
            if header && last.contains('\n') {
                rights.push(last.clone());
            }
            let indent = self.indent_of(number);
            for comment in &rights {
                lines_of(comment, indent).for_each(|line| push(&line));
            }
            if header && last.contains('\n') {
                push(self.line(number));
                continue;
            }
            let line = self.line(number).trim_end_matches(' ');
            let column = line.chars().count() + 1;
            let mut parts = last.split('\n');
            let first = parts.next().unwrap_or_default();
            push(&format!("{line} # {first}"));
            for part in parts {
                push(&format!("{:column$}# {part}", ""));
            }
        }
        out
    }
}

/// Writes the comments of `roots` into `text`, the YAML written from them
/// without comments; `placed` are the documents of `text` as read, which say
/// where each node is.
pub(crate) fn place(text: &str, roots: &[&Node], placed: &[Node]) -> Result<String> {
    if roots.len() != placed.len() {
        return Err(mismatch());
    }
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(index, _)| index + 1));
    let mut page = Page {
        text,
        starts,
        scalars: BTreeMap::new(),
        bottoms: BTreeMap::new(),
        tops: BTreeMap::new(),
        rights: BTreeMap::new(),
    };
    for root in placed {
        page.find_scalars(root);
    }
    for (root, read) in roots.iter().zip(placed) {
        page.place(root, read, None)?;
    }
    Ok(page.print())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{Position, Span};

    /// Gives a node the place of the bytes from `start` to `end` of `text`.
    fn at(mut node: Node, text: &str, start: usize, end: usize) -> Node {
        let position = |offset| Position::of_offset(text.as_bytes(), offset);
        node.set_span(Some(Span {
            start: position(start),
            end: position(end),
        }));
        node
    }

    fn noted(mut node: Node, top: &str, right: &str, bottom: &str) -> Node {
        let some = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        let comments = node.comments_mut();
        comments.top = some(top);
        comments.right = some(right);
        comments.bottom = some(bottom);
        node
    }

    fn styled(mut node: Node, style: Style) -> Node {
        node.set_style(style);
        node
    }

    #[test]
    fn finds_comments_anywhere_in_a_tree() {
        let commented = noted(Node::null(), "c", "", "");
        assert!(!has_comments(&Node::mapping([(
            Node::null(),
            Node::alias("a")
        )])));
        assert!(has_comments(&Node::sequence([commented.clone()])));
        assert!(has_comments(&Node::mapping([(
            commented.clone(),
            Node::null()
        )])));
        assert!(has_comments(&Node::mapping([(Node::null(), commented)])));
    }

    fn list_of(mut list: Node, items: [Node; 2]) -> Node {
        list.as_sequence_mut().unwrap().extend(items);
        list
    }

    #[test]
    fn puts_comments_on_lines_of_their_own_and_at_line_ends() {
        let text = "a:\n- x\n- |\n  l1\n  l2\nb: y\n";
        let tree = |x: Node, block: Node, list: Node, y: Node| {
            Node::mapping([
                (Node::scalar("a"), list_of(list, [x, block])),
                (Node::scalar("b"), y),
            ])
        };
        let literal = |node| styled(node, Style::Literal);
        let written = tree(
            noted(Node::scalar("x"), "above x", "after x\nand more", ""),
            noted(
                literal(Node::scalar("l1\nl2\n")),
                "above l",
                "header",
                "below l",
            ),
            noted(Node::sequence([]), "", "of list", "end\n\nof list"),
            noted(Node::scalar("y"), "", "after y", ""),
        );
        let placed = Node::mapping([
            (
                at(Node::scalar("a"), text, 0, 1),
                at(
                    styled(
                        Node::sequence([
                            at(Node::scalar("x"), text, 5, 6),
                            at(literal(Node::scalar("l1\nl2\n")), text, 9, 21),
                        ]),
                        Style::Block,
                    ),
                    text,
                    3,
                    21,
                ),
            ),
            (
                at(Node::scalar("b"), text, 21, 22),
                at(Node::scalar("y"), text, 24, 25),
            ),
        ]);
        let out = place(text, &[&written], &[placed]).unwrap();
        assert_eq!(
            out,
            "a: # of list\n# above x\n- x # after x\n    # and more\n\
             # above l\n- | # header\n  l1\n  l2\n# below l\n# end\n#\n# of list\nb: y # after y\n",
        );
    }

    #[test]
    fn refuses_what_it_cannot_place() {
        let text = "- a\n";
        let placed = Node::sequence([Node::scalar("a")]);
        for written in [Node::scalar("a"), Node::sequence([])] {
            assert!(place(text, &[&written], std::slice::from_ref(&placed)).is_err());
        }
        assert!(place(text, &[], std::slice::from_ref(&placed)).is_err());
        let bad = noted(Node::sequence([Node::scalar("a")]), "\u{1}", "", "");
        let error = place(text, &[&bad], &[placed]).unwrap_err();
        assert!(error.message().contains("control"));
    }
}
