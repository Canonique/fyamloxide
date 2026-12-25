// SPDX-FileCopyrightText: 2026 Progmasoft <support@progmasoft.com>
// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! The parser of libfyaml: its events, copied into [`Event`]s.
//!
//! Only the event parser is used, which keeps its own stack instead of
//! recursing, so the depth limit is checked before anything gets deep.

use std::cell::{Cell, OnceCell};
use std::marker::PhantomData;
use std::ptr::{self, NonNull};
use std::sync::Arc;

use fyamloxide_sys as sys;

use crate::comments;
use crate::error::{Error, ErrorKind, Position, Result, Span};
use crate::ffi::{self, Diag};
use crate::node::{Comments, Style};
use crate::options::ParseOptions;
use crate::schema::Schema;
use crate::tree::{Event, EventKind};

/// A parser over a text that it borrows: libfyaml reads the text in place.
///
/// The raw pointers make the type neither `Send` nor `Sync`: libfyaml counts
/// the references of its tokens, inputs and diagnostics without atomics.
#[allow(
    clippy::struct_field_names,
    reason = "the field is the libfyaml object"
)]
pub(crate) struct Parser<'a> {
    parser: NonNull<sys::fy_parser>,
    diag: Diag,
    input: &'a str,
    /// The position after the last byte of the input, found when first needed.
    end: OnceCell<Position>,
    /// Where the last token started, when the positions of libfyaml cannot be
    /// used: it takes U+0085, U+2028 and U+2029 for line breaks in documents of
    /// YAML 1.1, and not in every place.
    counted: Option<Cell<Position>>,
    comments: bool,
    name: Option<Arc<str>>,
    text: PhantomData<&'a str>,
}

/// An event of the parser, freed when it is dropped.
struct RawEvent<'p> {
    parser: NonNull<sys::fy_parser>,
    event: NonNull<sys::fy_event>,
    owner: PhantomData<&'p sys::fy_parser>,
}

impl Drop for RawEvent<'_> {
    fn drop(&mut self) {
        // SAFETY: the parser is alive, as the lifetime says, and returned this
        // event, which is freed only here.
        unsafe { sys::fy_parser_event_free(self.parser.as_ptr(), self.event.as_ptr()) }
    }
}

fn failed(what: &str) -> Error {
    Error::new(
        ErrorKind::Syntax,
        format!("libfyaml could not {what}"),
        None,
    )
}

impl<'a> Parser<'a> {
    pub(crate) fn new(input: &'a str, options: &ParseOptions) -> Result<Parser<'a>> {
        let limit = options.limits.max_input_bytes;
        if input.len() > limit {
            let message = format!("the input is longer than {limit} bytes");
            return Err(Error::new(ErrorKind::Limit, message, None));
        }
        let diag = Diag::new().ok_or_else(|| failed("start"))?;
        let version = if options.schema == Schema::Yaml11 {
            sys::fy_parse_cfg_flags::FYPCF_DEFAULT_VERSION_1_1
        } else {
            sys::fy_parse_cfg_flags::FYPCF_DEFAULT_VERSION_1_2
        };
        let mut flags = sys::fy_parse_cfg_flags::FYPCF_QUIET
            | sys::fy_parse_cfg_flags::FYPCF_COLLECT_DIAG
            | sys::fy_parse_cfg_flags::FYPCF_DISABLE_ACCELERATORS
            | sys::fy_parse_cfg_flags::FYPCF_DISABLE_DEPTH_LIMIT
            | version;
        if options.comments {
            flags |= sys::fy_parse_cfg_flags::FYPCF_KEEP_COMMENTS;
        }
        let config = sys::fy_parse_cfg {
            search_path: ptr::null(),
            flags,
            userdata: ptr::null_mut(),
            diag: diag.as_ptr(),
        };
        // SAFETY: the configuration is read during the call; the parser takes
        // its own reference of the diagnostic object.
        let parser = unsafe { sys::fy_parser_create(&raw const config) };
        let parser = Parser {
            parser: NonNull::new(parser).ok_or_else(|| failed("start"))?,
            diag,
            input,
            end: OnceCell::new(),
            counted: (!input.is_ascii() && input.contains(['\u{85}', '\u{2028}', '\u{2029}']))
                .then(|| Cell::new(Position::START)),
            comments: options.comments,
            name: options.name.clone(),
            text: PhantomData,
        };
        // SAFETY: the pointer and the length are those of `input`, which the
        // parser does not outlive.
        let status = unsafe {
            sys::fy_parser_set_string(parser.parser.as_ptr(), input.as_ptr().cast(), input.len())
        };
        if status != 0 {
            return Err(failed("take the input"));
        }
        Ok(parser)
    }

    /// The next event, or `None` after the last.
    pub(crate) fn next_event(&mut self) -> Result<Option<Event>> {
        loop {
            // SAFETY: the parser is alive and has its input.
            let event = unsafe { sys::fy_parser_parse(self.parser.as_ptr()) };
            let Some(event) = NonNull::new(event) else {
                // SAFETY: the parser is alive.
                let broken = unsafe { sys::fy_parser_get_stream_error(self.parser.as_ptr()) };
                return match self.diag.first_error() {
                    Some(error) => Err(self.error(&error)),
                    None if broken => Err(failed("read the input").in_file(self.name.as_ref())),
                    None => Ok(None),
                };
            };
            let event = RawEvent {
                parser: self.parser,
                event,
                owner: PhantomData,
            };
            if let Some(error) = self.diag.first_error() {
                return Err(self.error(&error));
            }
            if let Some(event) = self.convert(&event)? {
                return Ok(Some(event));
            }
        }
    }

    fn error(&self, error: &ffi::DiagError) -> Error {
        // SAFETY: the token of an error is null or held by the diagnostic
        // object, which is alive.
        let at = unsafe { start_of(error.token) }.map(|at| self.within(at));
        let at = at.or_else(|| {
            let line = error.line?;
            let column = error.column.unwrap_or(1);
            Some(Position::of_line_column(self.input, line, column))
        });
        Error::new(ErrorKind::Syntax, error.message.clone(), at).in_file(self.name.as_ref())
    }

    /// The position as this crate counts lines. libfyaml can also put the end of
    /// a text on a line after it.
    fn within(&self, at: Position) -> Position {
        if at.offset < self.input.len() {
            let Some(counted) = &self.counted else {
                return at;
            };
            // Tokens come in their order, so the text is counted through once.
            let from = counted.get();
            let from = if from.offset <= at.offset {
                from
            } else {
                Position::START
            };
            from.forward(self.input.as_bytes(), at.offset)
        } else {
            // Each collection that is open at the end of the input ends there, so
            // the input is not counted through again for each.
            *self
                .end
                .get_or_init(|| Position::of_offset(self.input.as_bytes(), self.input.len()))
        }
    }

    /// Copies an event; `None` for the start and the end of the stream.
    fn convert(&self, raw: &RawEvent<'_>) -> Result<Option<Event>> {
        let event = raw.event.as_ptr();
        // SAFETY: the event is alive until `raw` is dropped, and these read it;
        // the tokens they return live as long as it does.
        let (kind, token, anchor, tag) = unsafe {
            (
                sys::fy_event_get_type(event),
                sys::fy_event_get_token(event),
                sys::fy_event_get_anchor_token(event),
                sys::fy_event_get_tag_token(event),
            )
        };
        // SAFETY: as above; the token is null or alive.
        let span = unsafe { span_of(token) }.map(|span| {
            let start = self.within(span.start);
            if let Some(counted) = &self.counted {
                counted.set(start);
            }
            Span {
                start,
                end: self.within(span.end),
            }
        });
        let at = span.map(|span| span.start);
        let collection_style = || {
            // SAFETY: the event is alive.
            let style = unsafe { sys::fy_event_get_node_style(event) };
            if style == sys::fy_node_style::FYNS_FLOW {
                Style::Flow
            } else {
                Style::Block
            }
        };
        let kind = match kind {
            sys::fy_event_type::FYET_DOCUMENT_START => EventKind::DocumentStart,
            sys::fy_event_type::FYET_DOCUMENT_END => EventKind::DocumentEnd,
            sys::fy_event_type::FYET_SEQUENCE_START => EventKind::SequenceStart(collection_style()),
            sys::fy_event_type::FYET_MAPPING_START => EventKind::MappingStart(collection_style()),
            sys::fy_event_type::FYET_SEQUENCE_END | sys::fy_event_type::FYET_MAPPING_END => {
                EventKind::End
            }
            sys::fy_event_type::FYET_SCALAR => {
                // SAFETY: the token is null or alive.
                let style = unsafe { scalar_style(token) };
                // SAFETY: as above.
                let text = unsafe { self.text(token, at) }?;
                EventKind::Scalar(text, style)
            }
            // SAFETY: as above.
            sys::fy_event_type::FYET_ALIAS => EventKind::Alias(unsafe { self.text(token, at) }?),
            _ => return Ok(None),
        };
        let mut comments = Comments::default();
        if self.comments {
            for token in [anchor, tag, token] {
                // SAFETY: each token is null or alive as long as the event.
                unsafe { add_comments(&mut comments, token) };
            }
        }
        let optional = |token: *mut sys::fy_token| {
            if token.is_null() {
                return Ok(None);
            }
            // SAFETY: the token is alive as long as the event.
            unsafe { self.text(token, at) }.map(Some)
        };
        Ok(Some(Event {
            kind,
            anchor: optional(anchor)?,
            tag: optional(tag)?,
            comments,
            span,
        }))
    }

    /// The text of a token, empty for none.
    ///
    /// # Safety
    ///
    /// `token` is null or a live token of this parser.
    unsafe fn text(&self, token: *mut sys::fy_token, at: Option<Position>) -> Result<String> {
        if token.is_null() {
            return Ok(String::new());
        }
        let mut length = 0;
        // SAFETY: the caller's token is alive.
        let text = unsafe { sys::fy_token_get_text(token, &raw mut length) };
        if text.is_null() {
            return Err(failed("read a value").in_file(self.name.as_ref()));
        }
        // SAFETY: libfyaml returned `length` bytes that the token owns, and
        // they are copied here.
        let bytes = unsafe { ffi::bytes(text, length) };
        String::from_utf8(bytes.to_vec()).map_err(|_| {
            Error::new(ErrorKind::Encoding, "a value is not UTF-8", at).in_file(self.name.as_ref())
        })
    }
}

impl Drop for Parser<'_> {
    fn drop(&mut self) {
        // SAFETY: the parser was created by fy_parser_create and is destroyed
        // once; every event of it has been freed, as each is dropped before
        // the next is asked for.
        unsafe { sys::fy_parser_destroy(self.parser.as_ptr()) }
    }
}

/// The position of a mark of libfyaml.
///
/// # Safety
///
/// `mark` is null or points to a live mark.
unsafe fn position(mark: *const sys::fy_mark) -> Option<Position> {
    // SAFETY: the caller's mark is null or alive.
    let mark = unsafe { mark.as_ref() }?;
    Some(Position {
        line: usize::try_from(mark.line).ok()? + 1,
        column: usize::try_from(mark.column).ok()? + 1,
        offset: mark.input_pos,
    })
}

/// Where a token starts, its quote or indicator included.
///
/// # Safety
///
/// `token` is null or a live token.
unsafe fn start_of(token: *mut sys::fy_token) -> Option<Position> {
    if token.is_null() {
        return None;
    }
    // SAFETY: the token is alive, and so is the mark it returns.
    unsafe { position(sys::fy_token_style_start_mark(token)) }
}

/// Where a token starts and ends.
///
/// # Safety
///
/// `token` is null or a live token.
unsafe fn span_of(token: *mut sys::fy_token) -> Option<Span> {
    if token.is_null() {
        return None;
    }
    // SAFETY: the token is alive, and so are the marks it returns.
    unsafe {
        let start = start_of(token)?;
        let end = position(sys::fy_token_style_end_mark(token))?;
        Some(Span { start, end })
    }
}

/// How a scalar token is written.
///
/// # Safety
///
/// `token` is null or a live scalar token.
unsafe fn scalar_style(token: *mut sys::fy_token) -> Style {
    if token.is_null() {
        return Style::Plain;
    }
    // SAFETY: the caller's token is alive.
    match unsafe { sys::fy_token_scalar_style(token) } {
        sys::fy_scalar_style::FYSS_SINGLE_QUOTED => Style::SingleQuoted,
        sys::fy_scalar_style::FYSS_DOUBLE_QUOTED => Style::DoubleQuoted,
        sys::fy_scalar_style::FYSS_LITERAL => Style::Literal,
        sys::fy_scalar_style::FYSS_FOLDED => Style::Folded,
        _ => Style::Plain,
    }
}

/// Adds the comments of a token to `comments`.
///
/// # Safety
///
/// `token` is null or a live token.
unsafe fn add_comments(comments: &mut Comments, token: *mut sys::fy_token) {
    if token.is_null() {
        return;
    }
    let places = [
        (sys::fy_comment_placement::fycp_top, &mut comments.top),
        (sys::fy_comment_placement::fycp_right, &mut comments.right),
        (sys::fy_comment_placement::fycp_bottom, &mut comments.bottom),
    ];
    for (placement, slot) in places {
        // SAFETY: the token is alive; the string it returns belongs to it and
        // is copied at once.
        let text = unsafe { ffi::lossy(sys::fy_token_get_comment(token, placement)) };
        if let Some(text) = text {
            // libfyaml takes characters in a comment that YAML does not allow
            // there; they are left out, so that what is read can be written.
            let text: String = text
                .chars()
                .filter(|&c| c == '\r' || comments::is_allowed(c))
                .collect();
            // A comment block may end with its line break.
            let text = text.trim_end_matches(['\n', '\r']).to_owned();
            *slot = Some(match slot.take() {
                Some(earlier) => format!("{earlier}\n{text}"),
                None => text,
            });
        }
    }
}
