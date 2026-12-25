// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! Documents: reading them, looking into them and writing them.

use std::path::Path;

use crate::comments;
use crate::emit::Emitter;
use crate::error::{Error, ErrorKind, Position, Result};
use crate::node::{Node, sequence_index, steps};
use crate::options::{EmitOptions, Limits, ParseOptions};
use crate::parse::Parser;
use crate::resolve::{Analysis, Budget};
use crate::schema::Schema;
use crate::tree::{Builder, EventKind, named};
use crate::write;

/// One YAML document: its root node, and the options it was read with, which
/// decide how it is typed and checked.
///
/// ```
/// use fyamloxide::Document;
///
/// let mut document = Document::parse("servers:\n- name: a  # the first\n")?;
/// let name = document.pointer("/servers/0/name")?.and_then(|node| node.as_str());
/// assert_eq!(name, Some("a"));
///
/// if let Some(servers) = document.root_mut().get_mut("servers") {
///     if let Some(list) = servers.as_sequence_mut() {
///         list.push(fyamloxide::Node::mapping([("name".into(), "b".into())]));
///     }
/// }
/// assert_eq!(document.to_yaml()?, "servers:\n- name: a # the first\n- name: b\n");
/// # Ok::<(), fyamloxide::Error>(())
/// ```
#[derive(Debug, Clone, Default)]
pub struct Document {
    root: Node,
    options: ParseOptions,
}

/// Documents are equal when their roots are.
impl PartialEq for Document {
    fn eq(&self, other: &Document) -> bool {
        self.root == other.root
    }
}

impl Eq for Document {}

impl Document {
    /// A document of `root`, with the default options.
    #[must_use]
    pub fn new(root: impl Into<Node>) -> Document {
        Document::with_options(root, ParseOptions::new())
    }

    /// A document of `root`, typed and checked by `options`.
    #[must_use]
    pub fn with_options(root: impl Into<Node>, options: ParseOptions) -> Document {
        Document {
            root: root.into(),
            options,
        }
    }

    /// Reads the one document of a text, with the default [`ParseOptions`].
    /// An empty text is a document whose root is null.
    ///
    /// # Errors
    ///
    /// See [`ParseOptions::parse`].
    pub fn parse(input: &str) -> Result<Document> {
        ParseOptions::new().parse(input)
    }

    /// As [`Document::parse`], for bytes that must be UTF-8.
    ///
    /// # Errors
    ///
    /// The bytes are not UTF-8, or see [`ParseOptions::parse`].
    pub fn parse_slice(input: &[u8]) -> Result<Document> {
        ParseOptions::new().parse_slice(input)
    }

    /// As [`Document::parse`], for the content of a file, whose path the errors
    /// then report.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or see [`ParseOptions::parse`].
    pub fn from_file(path: impl AsRef<Path>) -> Result<Document> {
        ParseOptions::new().parse_file(path)
    }

    /// The root node.
    #[must_use]
    pub fn root(&self) -> &Node {
        &self.root
    }

    /// The root node, to change it.
    pub fn root_mut(&mut self) -> &mut Node {
        &mut self.root
    }

    /// The root node, giving up the document.
    #[must_use]
    pub fn into_root(self) -> Node {
        self.root
    }

    /// The name of the input, when it was given one.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.options.name.as_deref()
    }

    #[cfg(feature = "serde")]
    pub(crate) fn options(&self) -> &ParseOptions {
        &self.options
    }

    /// The schema that types the plain scalars.
    #[must_use]
    pub fn schema(&self) -> Schema {
        self.options.schema
    }

    fn analyze(&self) -> Result<Analysis<'_, '_>> {
        let analysis = Analysis::new(&self.root, &self.options, &mut Budget::default());
        named(analysis, self.options.name.as_ref())
    }

    /// Checks the document again, as parsing does: aliases, duplicate keys,
    /// merge keys, tags and limits. Useful after changing it.
    ///
    /// # Errors
    ///
    /// The first thing that is wrong.
    pub fn validate(&self) -> Result<()> {
        self.analyze().map(|_| ())
    }

    /// The node at a JSON Pointer (RFC 6901), such as `/servers/0/name`, with
    /// aliases and merge keys followed. `None` when there is no such node.
    ///
    /// # Errors
    ///
    /// The document does not pass [`Document::validate`].
    pub fn pointer(&self, pointer: &str) -> Result<Option<&Node>> {
        let analysis = self.analyze()?;
        let Some(steps) = steps(pointer) else {
            return Ok(None);
        };
        let mut node = analysis.follow(&self.root);
        for step in steps {
            let next = if let Some(items) = node.as_sequence() {
                sequence_index(&step).and_then(|index| items.get(index))
            } else {
                named(analysis.entries(node), self.options.name.as_ref())?
                    .into_iter()
                    .find(|(key, _)| analysis.follow(key).text() == Some(&step))
                    .map(|(_, value)| value)
            };
            let Some(next) = next else {
                return Ok(None);
            };
            node = analysis.follow(next);
        }
        Ok(Some(node))
    }

    /// The same document without aliases, anchors and merge keys: every alias
    /// is replaced by a copy of what it names, within the limits.
    ///
    /// # Errors
    ///
    /// The document does not pass [`Document::validate`].
    pub fn resolved(&self) -> Result<Document> {
        let analysis = self.analyze()?;
        let root = named(analysis.expand(&self.root), self.options.name.as_ref())?;
        Ok(Document::with_options(root, self.options.clone()))
    }

    /// The document as YAML. Aliases and anchors are written as they are.
    ///
    /// # Errors
    ///
    /// The tree holds what YAML cannot, such as an anchor with a space.
    pub fn to_yaml(&self) -> Result<String> {
        self.to_yaml_with(&EmitOptions::new())
    }

    /// As [`Document::to_yaml`], in the form of `options`.
    ///
    /// # Errors
    ///
    /// As [`Document::to_yaml`].
    pub fn to_yaml_with(&self, options: &EmitOptions) -> Result<String> {
        named(
            emit_yaml(&[&self.root], options),
            self.options.name.as_ref(),
        )
    }

    /// The document as JSON on one line, with aliases and merge keys followed
    /// and scalars typed by the schema.
    ///
    /// # Errors
    ///
    /// The document does not pass [`Document::validate`], or holds what JSON
    /// cannot: a custom tag, infinity, NaN, or a key that is a collection.
    pub fn to_json(&self) -> Result<String> {
        self.emit_json(sys_flags::JSON_ONELINE)
    }

    /// As [`Document::to_json`], indented over several lines.
    ///
    /// # Errors
    ///
    /// As [`Document::to_json`].
    pub fn to_json_pretty(&self) -> Result<String> {
        self.emit_json(sys_flags::JSON)
    }

    fn emit_json(&self, mode: u32) -> Result<String> {
        let resolved = self.resolved()?;
        let write = || {
            let flags = mode | sys_flags::WIDTH_INF | sys_flags::INDENT_2;
            let mut emitter = Emitter::new(flags)?;
            write::json(&mut emitter, &resolved.root, self.options.schema)?;
            emitter.finish()
        };
        named(write(), self.options.name.as_ref())
    }
}

/// The flags of the emitter this crate uses.
mod sys_flags {
    use fyamloxide_sys::fy_emitter_cfg_flags as flags;

    pub(super) const JSON: u32 = flags::FYECF_MODE_JSON;
    pub(super) const JSON_ONELINE: u32 = flags::FYECF_MODE_JSON_ONELINE;
    pub(super) const ORIGINAL: u32 = flags::FYECF_MODE_ORIGINAL;
    pub(super) const WIDTH_INF: u32 = flags::FYECF_WIDTH_INF;
    pub(super) const INDENT_2: u32 = flags::FYECF_INDENT_2;
    /// The indent is a field at this position.
    pub(super) const INDENT_UNIT: u32 = flags::FYECF_INDENT_1;
    pub(super) const NO_DIRECTIVES: u32 = flags::FYECF_VERSION_DIR_OFF | flags::FYECF_TAG_DIR_OFF;
}

fn emit_yaml(roots: &[&Node], options: &EmitOptions) -> Result<String> {
    let mut flags = sys_flags::ORIGINAL | sys_flags::NO_DIRECTIVES;
    flags |= u32::from(options.indent) * sys_flags::INDENT_UNIT;
    // Folding is left off: libfyaml changes some strings when it folds.
    flags |= sys_flags::WIDTH_INF;
    let mut emitter = Emitter::new(flags)?;
    let renames = write::yaml(&mut emitter, roots, options)?;
    let text = renames.restore(emitter.finish()?);
    if options.comments && roots.iter().any(|root| comments::has_comments(root)) {
        return comments::place(&text, roots, &places(&text)?);
    }
    Ok(text)
}

/// Reads what was just written, to know where its nodes are.
fn places(text: &str) -> Result<Vec<Node>> {
    let limits = Limits {
        max_input_bytes: usize::MAX,
        max_depth: usize::MAX,
        max_nodes: usize::MAX,
        max_documents: usize::MAX,
        ..Limits::default()
    };
    let options = ParseOptions::new().comments(false).limits(limits);
    let mut parser = Parser::new(text, &options)?;
    let mut builder = Builder::new(limits);
    let mut roots = Vec::new();
    while let Some(event) = parser.next_event()? {
        roots.extend(builder.push(event)?);
    }
    Ok(roots)
}

/// Writes documents as one YAML stream, each after the first starting with
/// `---`.
///
/// # Errors
///
/// As [`Document::to_yaml`].
pub fn to_yaml_all<'a>(
    documents: impl IntoIterator<Item = &'a Document>,
    options: &EmitOptions,
) -> Result<String> {
    let roots: Vec<&Node> = documents.into_iter().map(Document::root).collect();
    emit_yaml(&roots, options)
}

/// Reads the documents of a stream one at a time.
///
/// Made by [`ParseOptions::documents`]. It ends after its first error. The
/// limits are of the whole stream.
pub struct Documents<'a> {
    /// `None` once the stream has ended or failed.
    parser: Option<Parser<'a>>,
    builder: Builder,
    budget: Budget,
    options: ParseOptions,
    pending: Option<Error>,
}

impl std::fmt::Debug for Documents<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Documents")
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

impl Documents<'_> {
    /// Reads up to the end of the next document; `second` is where it started.
    fn read(&mut self) -> Result<Option<(Document, Option<Position>)>> {
        let Some(parser) = self.parser.as_mut() else {
            return Ok(None);
        };
        let mut start = None;
        while let Some(event) = parser.next_event()? {
            if matches!(event.kind, EventKind::DocumentStart) {
                start = event.span.map(|span| span.start);
            }
            let complete = named(self.builder.push(event), self.options.name.as_ref())?;
            if let Some(root) = complete {
                let analysis = Analysis::new(&root, &self.options, &mut self.budget);
                named(analysis.map(|_| ()), self.options.name.as_ref())?;
                let document = Document::with_options(root, self.options.clone());
                return Ok(Some((document, start)));
            }
        }
        Ok(None)
    }
}

impl Iterator for Documents<'_> {
    type Item = Result<Document>;

    fn next(&mut self) -> Option<Result<Document>> {
        if let Some(error) = self.pending.take() {
            self.parser = None;
            return Some(Err(error));
        }
        match self.read() {
            Ok(Some((document, _))) => Some(Ok(document)),
            Ok(None) => {
                self.parser = None;
                None
            }
            Err(error) => {
                self.parser = None;
                Some(Err(error))
            }
        }
    }
}

impl std::iter::FusedIterator for Documents<'_> {}

impl ParseOptions {
    /// Reads the documents of a stream one at a time.
    ///
    /// ```
    /// use fyamloxide::ParseOptions;
    ///
    /// let mut names = Vec::new();
    /// for document in ParseOptions::new().documents("--- a\n--- b\n") {
    ///     names.extend(document?.root().text().map(str::to_owned));
    /// }
    /// assert_eq!(names, ["a", "b"]);
    /// # Ok::<(), fyamloxide::Error>(())
    /// ```
    #[must_use]
    pub fn documents<'a>(&self, input: &'a str) -> Documents<'a> {
        let (parser, pending) = match Parser::new(input, self) {
            Ok(parser) => (Some(parser), None),
            Err(error) => (None, Some(error.in_file(self.name.as_ref()))),
        };
        Documents {
            parser,
            builder: Builder::new(self.limits),
            budget: Budget::default(),
            options: self.clone(),
            pending,
        }
    }

    /// Reads all documents of a stream.
    ///
    /// # Errors
    ///
    /// As [`ParseOptions::parse`].
    pub fn parse_all(&self, input: &str) -> Result<Vec<Document>> {
        self.documents(input).collect()
    }

    /// Reads the one document of a text. An empty text is a document whose
    /// root is null.
    ///
    /// # Errors
    ///
    /// The text is not YAML, has more than one document, passes a limit, or
    /// has what the options refuse.
    pub fn parse(&self, input: &str) -> Result<Document> {
        let mut documents = self.documents(input);
        let first = documents.next().transpose()?;
        let Some(first) = first else {
            return Ok(Document::with_options(Node::scalar(""), self.clone()));
        };
        match documents.read()? {
            None => Ok(first),
            Some((_, at)) => {
                let message = "expected one document, found another";
                let error = Error::new(ErrorKind::Syntax, message, at);
                Err(error.in_file(self.name.as_ref()))
            }
        }
    }

    /// As [`ParseOptions::parse`], for bytes that must be UTF-8.
    ///
    /// # Errors
    ///
    /// The bytes are not UTF-8, or as [`ParseOptions::parse`].
    pub fn parse_slice(&self, input: &[u8]) -> Result<Document> {
        self.parse(self.text(input)?)
    }

    /// The text of bytes, which must be UTF-8.
    pub(crate) fn text<'a>(&self, input: &'a [u8]) -> Result<&'a str> {
        std::str::from_utf8(input).map_err(|error| {
            let at = Position::of_offset(input, error.valid_up_to());
            Error::new(ErrorKind::Encoding, "the input is not UTF-8", Some(at))
                .in_file(self.name.as_ref())
        })
    }

    /// As [`ParseOptions::parse`], for the content of a file. Errors report its
    /// path, unless [`ParseOptions::name`] gave another name. No more of the
    /// file is read than the limit on the input.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or as [`ParseOptions::parse`].
    pub fn parse_file(&self, path: impl AsRef<Path>) -> Result<Document> {
        use std::io::Read;

        let path = path.as_ref();
        let mut options = self.clone();
        if options.name.is_none() {
            options.name = Some(path.display().to_string().into());
        }
        let limit = u64::try_from(options.limits.max_input_bytes).unwrap_or(u64::MAX);
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            // One byte more than the limit shows that it is passed.
            .and_then(|file| file.take(limit.saturating_add(1)).read_to_end(&mut bytes))
            .map_err(|error| {
                Error::new(ErrorKind::Io, error.to_string(), None).in_file(options.name.as_ref())
            })?;
        if bytes.len() > options.limits.max_input_bytes {
            let message = format!("the input is longer than {limit} bytes");
            let error = Error::new(ErrorKind::Limit, message, None);
            return Err(error.in_file(options.name.as_ref()));
        }
        options.parse_slice(&bytes)
    }
}

/// Reads all documents of a stream, with the default [`ParseOptions`].
///
/// # Errors
///
/// As [`ParseOptions::parse`].
pub fn parse_all(input: &str) -> Result<Vec<Document>> {
    ParseOptions::new().parse_all(input)
}
