// SPDX-FileCopyrightText: 2026 Progmasoft <support@progmasoft.com>
// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! The error of the crate and the positions it reports.

use std::fmt;
use std::sync::Arc;

/// A place in a YAML text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Position {
    /// The line, from 1.
    pub line: usize,
    /// The column in characters, from 1. A tab counts as libfyaml counts it.
    pub column: usize,
    /// The offset in bytes from the start of the input, from 0.
    pub offset: usize,
}

impl Position {
    /// The start of a text.
    pub(crate) const START: Position = Position {
        line: 1,
        column: 1,
        offset: 0,
    };

    /// The position of the byte at `offset` of `text`. A line ends with `\n`,
    /// `\r\n` or `\r`, as libfyaml counts them in YAML 1.2.
    pub(crate) fn of_offset(text: &[u8], offset: usize) -> Position {
        Position::START.forward(text, offset)
    }

    /// Where to count from for `offset`: this position, or the start of the text
    /// when this one is after it.
    pub(crate) fn or_start(self, offset: usize) -> Position {
        if self.offset <= offset {
            self
        } else {
            Position::START
        }
    }

    /// The position of the byte at `offset` of `text`, counted from this one,
    /// which is not after it.
    pub(crate) fn forward(self, text: &[u8], offset: usize) -> Position {
        let offset = offset.min(text.len());
        let mut line = self.line;
        let mut column = self.column;
        let from = self.offset.min(offset);
        let mut start = from;
        for index in from..offset {
            // Of `\r\n` the `\n` is the end.
            let ends = text[index] == b'\n'
                || (text[index] == b'\r' && text.get(index + 1) != Some(&b'\n'));
            if ends {
                line += 1;
                column = 1;
                start = index + 1;
            }
        }
        // Columns count characters, not bytes, and not the byte order mark.
        let mut written = &text[start..offset];
        if start == 0 {
            written = written.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(written);
        }
        column += written.iter().filter(|&&byte| byte & 0xC0 != 0x80).count();
        Position {
            line,
            column,
            offset,
        }
    }

    /// The position of a line and a column, both from 1, clamped to the text.
    pub(crate) fn of_line_column(text: &str, line: usize, column: usize) -> Position {
        let bytes = text.as_bytes();
        let mut start = 0;
        for _ in 1..line {
            let Some(index) = text[start..].find(['\n', '\r']) else {
                return Position::of_offset(bytes, text.len());
            };
            start += index + 1;
            if bytes[start - 1] == b'\r' && bytes.get(start) == Some(&b'\n') {
                start += 1;
            }
        }
        let rest = &text[start..];
        let rest = &rest[..rest.find(['\n', '\r']).unwrap_or(rest.len())];
        let within = rest
            .char_indices()
            .nth(column.saturating_sub(1))
            .map_or(rest.len(), |(index, _)| index);
        Position::of_offset(bytes, start + within)
    }
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {} column {}", self.line, self.column)
    }
}

/// Where a node starts and ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    /// Where the node starts: its quote or indicator, or its first child.
    pub start: Position,
    /// Just after the node.
    pub end: Position,
}

/// What kind of failure an [`Error`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The input is not YAML.
    Syntax,
    /// The input is not UTF-8.
    Encoding,
    /// A limit of [`Limits`](crate::Limits) was passed.
    Limit,
    /// A mapping has a key twice.
    DuplicateKey,
    /// An alias names no anchor, names a node it is part of, or aliases are
    /// not allowed.
    Alias,
    /// A tag does not fit its node, or is not allowed.
    Tag,
    /// A merge key `<<` has a value that is not a mapping or a list of them.
    Merge,
    /// A value is not of the type that was asked for.
    Type,
    /// The document cannot be written.
    Emit,
    /// Reading or writing failed.
    Io,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Repr {
    kind: ErrorKind,
    message: String,
    position: Option<Position>,
    file: Option<Arc<str>>,
}

/// Why something could not be read or written, and where.
///
/// Displayed as `file:line:column: message` when the input has a name, and as
/// `line L column C: message` when it has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(Box<Repr>);

/// A result of this crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub(crate) fn new(
        kind: ErrorKind,
        message: impl Into<String>,
        position: Option<Position>,
    ) -> Error {
        Error(Box::new(Repr {
            kind,
            message: message.into(),
            position,
            file: None,
        }))
    }

    /// The same error, naming its file, unless it names one already.
    pub(crate) fn in_file(mut self, file: Option<&Arc<str>>) -> Error {
        if self.0.file.is_none() {
            self.0.file = file.cloned();
        }
        self
    }

    /// The same error at `position`, unless it has one already.
    #[cfg(feature = "serde")]
    pub(crate) fn at(mut self, position: Option<Position>) -> Error {
        if self.0.position.is_none() {
            self.0.position = position;
        }
        self
    }

    /// What kind of failure this is.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        self.0.kind
    }

    /// What is wrong, without the position and the file.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.0.message
    }

    /// Where it is wrong. There is none for an error about a node that was
    /// built rather than read.
    #[must_use]
    pub fn position(&self) -> Option<Position> {
        self.0.position
    }

    /// The name of the input, when it was given one.
    #[must_use]
    pub fn file(&self) -> Option<&str> {
        self.0.file.as_deref()
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.0.file, self.0.position) {
            (Some(file), Some(at)) => write!(f, "{file}:{}:{}: ", at.line, at.column)?,
            (Some(file), None) => write!(f, "{file}: ")?,
            (None, Some(at)) => write!(f, "{at}: ")?,
            (None, None) => {}
        }
        f.write_str(&self.0.message)
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_count_characters_and_bytes() {
        let text = "a: ü\nbß: 1\n";
        assert_eq!(
            Position::of_offset(text.as_bytes(), 0),
            Position {
                line: 1,
                column: 1,
                offset: 0
            }
        );
        let at = Position::of_offset(text.as_bytes(), 9);
        assert_eq!((at.line, at.column, at.offset), (2, 3, 9));
        assert_eq!(Position::of_line_column(text, 2, 3), at);
        let end = Position::of_offset(text.as_bytes(), 999);
        assert_eq!((end.line, end.column, end.offset), (3, 1, text.len()));
        assert_eq!(Position::of_line_column(text, 9, 1), end);
        assert_eq!(Position::of_line_column(text, 1, 99).offset, 5);
    }

    #[test]
    fn positions_follow_every_line_break_and_skip_the_byte_order_mark() {
        // `\n`, `\r\n` and `\r`, with two, one and no characters between them.
        let text = "\u{feff}ab\r\ncd\ref\nc\rx";
        let place = |offset| {
            let at = Position::of_offset(text.as_bytes(), offset);
            (at.line, at.column)
        };
        assert_eq!(place(3), (1, 1));
        assert_eq!(place(5), (1, 3));
        assert_eq!(place(7), (2, 1));
        assert_eq!(place(10), (3, 1));
        assert_eq!(place(13), (4, 1));
        assert_eq!(place(15), (5, 1));
        for (line, column, offset) in [(2, 2, 8), (3, 1, 10), (4, 1, 13), (5, 1, 15)] {
            assert_eq!(Position::of_line_column(text, line, column).offset, offset);
        }
        // Only a `\n` belongs to the `\r` before it.
        assert_eq!(Position::of_line_column("a\rb\n\nc", 3, 1).offset, 4);
        assert_eq!(Position::of_line_column("a\n\nb", 3, 1).offset, 3);
        assert_eq!(Position::of_line_column("a\r\n\r\nb", 3, 1).offset, 5);
    }

    #[test]
    fn counts_on_from_an_earlier_position() {
        let text = "\u{feff}ab\r\ncd\ref\nc\rx".as_bytes();
        for from in [0, 3, 4, 7, 8, 12, text.len()] {
            let from = Position::of_offset(text, from);
            for offset in from.offset..=text.len() {
                let counted = from.forward(text, offset);
                assert_eq!(counted, Position::of_offset(text, offset));
            }
            // The whole text is not counted again when it need not be.
            assert_eq!(from.or_start(from.offset), from);
            assert_eq!(from.or_start(from.offset + 1), from);
        }
        assert_eq!(Position::of_offset(text, 8).or_start(7), Position::START);
    }

    #[test]
    fn displays_what_it_knows() {
        let at = Some(Position {
            line: 3,
            column: 5,
            offset: 9,
        });
        let file: Arc<str> = "a.yaml".into();
        let error = Error::new(ErrorKind::Syntax, "bad", at);
        assert_eq!(error.to_string(), "line 3 column 5: bad");
        assert_eq!(error.clone().in_file(None).file(), None);
        let error = error.in_file(Some(&file));
        assert_eq!(error.to_string(), "a.yaml:3:5: bad");
        let other: Arc<str> = "b.yaml".into();
        assert_eq!(error.in_file(Some(&other)).file(), Some("a.yaml"));
        let error = Error::new(ErrorKind::Io, "gone", None);
        assert_eq!(error.to_string(), "gone");
        assert_eq!(error.in_file(Some(&file)).to_string(), "a.yaml: gone");
    }
}
