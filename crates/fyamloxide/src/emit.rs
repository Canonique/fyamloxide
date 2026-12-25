// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! The emitter of libfyaml, driven by events.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::{self, NonNull};

use fyamloxide_sys as sys;

use crate::error::{Error, ErrorKind, Result};
use crate::ffi::Diag;
use crate::node::Style;
use crate::write::{EmitEvent, Sink};

/// Appends what the emitter writes to the `Vec<u8>` behind `user`.
///
/// # Safety
///
/// `user` points to a `Vec<u8>` that nothing else uses during the call, and
/// `text` to `length` bytes.
unsafe extern "C" fn collect(
    _emitter: *mut sys::fy_emitter,
    _kind: sys::fy_emitter_write_type::Type,
    text: *const c_char,
    length: c_int,
    user: *mut c_void,
) -> c_int {
    let Ok(size) = usize::try_from(length) else {
        return length;
    };
    // SAFETY: the caller gives the vector and the bytes.
    unsafe {
        let out = &mut *user.cast::<Vec<u8>>();
        out.extend_from_slice(crate::ffi::bytes(text, size));
    }
    length
}

/// An emitter of libfyaml and the bytes it has written. Neither `Send` nor
/// `Sync`, by its raw pointers.
#[allow(
    clippy::struct_field_names,
    reason = "the field is the libfyaml object"
)]
pub(crate) struct Emitter {
    emitter: NonNull<sys::fy_emitter>,
    diag: Diag,
    /// From `Box::into_raw`; libfyaml writes to it through `collect`.
    out: NonNull<Vec<u8>>,
}

/// An event that has not been given to the emitter yet.
struct Pending<'e> {
    emitter: &'e Emitter,
    event: NonNull<sys::fy_event>,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        // SAFETY: the event was created by this emitter and not emitted.
        unsafe { sys::fy_emit_event_free(self.emitter.emitter.as_ptr(), self.event.as_ptr()) }
    }
}

impl Pending<'_> {
    /// The event, whose ownership goes to the caller.
    fn take(self) -> *mut sys::fy_event {
        let event = self.event.as_ptr();
        std::mem::forget(self);
        event
    }
}

fn pointer(text: Option<&CStr>) -> *const c_char {
    text.map_or(ptr::null(), CStr::as_ptr)
}

fn node_style(flow: bool) -> sys::fy_node_style::Type {
    if flow {
        sys::fy_node_style::FYNS_FLOW
    } else {
        sys::fy_node_style::FYNS_BLOCK
    }
}

fn scalar_style(style: Style) -> sys::fy_scalar_style::Type {
    match style {
        Style::SingleQuoted => sys::fy_scalar_style::FYSS_SINGLE_QUOTED,
        Style::DoubleQuoted => sys::fy_scalar_style::FYSS_DOUBLE_QUOTED,
        Style::Literal => sys::fy_scalar_style::FYSS_LITERAL,
        Style::Folded => sys::fy_scalar_style::FYSS_FOLDED,
        _ => sys::fy_scalar_style::FYSS_PLAIN,
    }
}

impl Emitter {
    pub(crate) fn new(flags: sys::fy_emitter_cfg_flags::Type) -> Result<Emitter> {
        let failed = || Error::new(ErrorKind::Emit, "libfyaml could not start", None);
        let diag = Diag::new().ok_or_else(failed)?;
        let out = NonNull::from(Box::leak(Box::new(Vec::<u8>::new())));
        // SAFETY: the extended configuration is plain data for which all zeroes
        // is valid: no colors, no output of its own.
        let mut config: sys::fy_emitter_xcfg = unsafe { std::mem::zeroed() };
        config.cfg = sys::fy_emitter_cfg {
            flags: flags | sys::fy_emitter_cfg_flags::FYECF_EXTENDED_CFG,
            output: Some(collect),
            userdata: out.as_ptr().cast(),
            diag: diag.as_ptr(),
        };
        config.xflags = sys::fy_emitter_xcfg_flags::FYEXCF_PRESERVE_FLOW_LAYOUT;
        // SAFETY: FYECF_EXTENDED_CFG says that the `cfg` given is the first
        // member of a `fy_emitter_xcfg`, so the pointer is to the whole of it.
        // It is copied; the vector outlives the emitter, and the emitter takes
        // its own reference of the diagnostic object.
        let emitter = unsafe { sys::fy_emitter_create((&raw const config).cast()) };
        let Some(emitter) = NonNull::new(emitter) else {
            // SAFETY: `out` came from a leaked box and has no other user.
            drop(unsafe { Box::from_raw(out.as_ptr()) });
            return Err(failed());
        };
        Ok(Emitter { emitter, diag, out })
    }

    fn error(&self, what: &str) -> Error {
        let message = self.diag.first_error().map_or_else(
            || format!("libfyaml could not write {what}"),
            |error| error.message,
        );
        Error::new(ErrorKind::Emit, message, None)
    }

    fn pending(&self, event: *mut sys::fy_event, what: &str) -> Result<Pending<'_>> {
        match NonNull::new(event) {
            Some(event) => Ok(Pending {
                emitter: self,
                event,
            }),
            None => Err(self.error(what)),
        }
    }

    fn emit(&self, event: Pending<'_>) -> Result<()> {
        let event = event.take();
        // SAFETY: the event was created by this emitter; the call takes it,
        // whether it succeeds or not.
        let status = unsafe { sys::fy_emit_event(self.emitter.as_ptr(), event) };
        if status == 0 {
            Ok(())
        } else {
            Err(self.error("the document"))
        }
    }

    /// An event without arguments beyond its type.
    fn bare(&self, kind: sys::fy_event_type::Type) -> Result<Pending<'_>> {
        // SAFETY: the stream events take no further argument.
        let event = unsafe { sys::fy_emit_event_create(self.emitter.as_ptr(), kind) };
        self.pending(event, "the stream")
    }

    fn scalar(
        &self,
        style: sys::fy_scalar_style::Type,
        text: &str,
        anchor: Option<&CStr>,
        tag: Option<&CStr>,
    ) -> Result<Pending<'_>> {
        // libfyaml reads the length as 32 bits on Windows.
        if u32::try_from(text.len()).map_or(true, |length| length == u32::MAX) {
            return Err(Error::new(
                ErrorKind::Emit,
                "a scalar of 4 GiB or more",
                None,
            ));
        }
        // SAFETY: a scalar takes its style, its text as a pointer and a length,
        // and its anchor and tag as strings or null; all are copied.
        let event = unsafe {
            sys::fy_emit_event_create(
                self.emitter.as_ptr(),
                sys::fy_event_type::FYET_SCALAR,
                style,
                text.as_ptr().cast::<c_char>(),
                text.len(),
                pointer(anchor),
                pointer(tag),
            )
        };
        self.pending(event, "a scalar")
    }

    /// Lets a flow collection be written on one line.
    ///
    /// libfyaml keeps a flow collection on one line when the tokens of its
    /// start and end are on one line of the input, and writes each entry on a
    /// line of its own when its end has no token. The events made here have no
    /// input, so their tokens are all on line 0; an end has none until it is
    /// given one.
    fn mark_oneline(&self, end: &Pending<'_>, mapping: bool) -> Result<()> {
        // There is no way to make a token by itself. A scalar event has one,
        // which is moved over.
        let carrier = self.scalar(sys::fy_scalar_style::FYSS_PLAIN, "", None, None)?;
        // SAFETY: both events are alive and not emitted, and their types say
        // which member of their union is used. The reference of the token moves
        // from the one to the other, which releases it with the event.
        unsafe {
            let token = sys::fy_event_get_token(carrier.event.as_ptr());
            let carrier = &mut *carrier.event.as_ptr();
            carrier.__bindgen_anon_1.scalar.value = ptr::null_mut();
            let end = &mut *end.event.as_ptr();
            if mapping {
                end.__bindgen_anon_1.mapping_end.mapping_end = token;
            } else {
                end.__bindgen_anon_1.sequence_end.sequence_end = token;
            }
        }
        Ok(())
    }

    /// What was written.
    pub(crate) fn finish(self) -> Result<String> {
        // SAFETY: the vector is alive and libfyaml does not write during this.
        let out = std::mem::take(unsafe { &mut *self.out.as_ptr() });
        String::from_utf8(out)
            .map_err(|_| Error::new(ErrorKind::Emit, "the output is not UTF-8", None))
    }
}

impl Sink for Emitter {
    fn event(&mut self, event: EmitEvent<'_>) -> Result<()> {
        let this: &Emitter = self;
        match event {
            EmitEvent::StreamStart => this.emit(this.bare(sys::fy_event_type::FYET_STREAM_START)?),
            EmitEvent::StreamEnd => this.emit(this.bare(sys::fy_event_type::FYET_STREAM_END)?),
            EmitEvent::DocumentStart { implicit } => {
                // SAFETY: a document start takes whether it is implicit, a
                // version or null and a list of tags or null.
                let event = unsafe {
                    sys::fy_emit_event_create(
                        this.emitter.as_ptr(),
                        sys::fy_event_type::FYET_DOCUMENT_START,
                        c_int::from(implicit),
                        ptr::null::<sys::fy_version>(),
                        ptr::null::<*const sys::fy_tag>(),
                    )
                };
                this.emit(this.pending(event, "a document")?)
            }
            EmitEvent::DocumentEnd => {
                // SAFETY: a document end takes whether it is implicit.
                let event = unsafe {
                    sys::fy_emit_event_create(
                        this.emitter.as_ptr(),
                        sys::fy_event_type::FYET_DOCUMENT_END,
                        c_int::from(true),
                    )
                };
                this.emit(this.pending(event, "a document")?)
            }
            EmitEvent::Scalar {
                style,
                text,
                anchor,
                tag,
            } => {
                let style = scalar_style(style);
                this.emit(this.scalar(style, &text, anchor.as_deref(), tag.as_deref())?)
            }
            EmitEvent::Alias { name } => {
                // SAFETY: an alias takes the name as a string, which is copied.
                let event = unsafe {
                    sys::fy_emit_event_create(
                        this.emitter.as_ptr(),
                        sys::fy_event_type::FYET_ALIAS,
                        name.as_ptr(),
                    )
                };
                this.emit(this.pending(event, "an alias")?)
            }
            EmitEvent::Start {
                mapping,
                flow,
                anchor,
                tag,
            } => {
                let kind = if mapping {
                    sys::fy_event_type::FYET_MAPPING_START
                } else {
                    sys::fy_event_type::FYET_SEQUENCE_START
                };
                // SAFETY: the start of a collection takes its style and its
                // anchor and tag as strings or null.
                let event = unsafe {
                    sys::fy_emit_event_create(
                        this.emitter.as_ptr(),
                        kind,
                        node_style(flow),
                        pointer(anchor.as_deref()),
                        pointer(tag.as_deref()),
                    )
                };
                this.emit(this.pending(event, "a collection")?)
            }
            EmitEvent::End { mapping, oneline } => {
                let kind = if mapping {
                    sys::fy_event_type::FYET_MAPPING_END
                } else {
                    sys::fy_event_type::FYET_SEQUENCE_END
                };
                let event = this.bare(kind)?;
                if oneline {
                    this.mark_oneline(&event, mapping)?;
                }
                this.emit(event)
            }
        }
    }
}

impl Drop for Emitter {
    fn drop(&mut self) {
        // SAFETY: the emitter was created by fy_emitter_create and is destroyed
        // once; only then is the vector it writes to freed.
        unsafe {
            sys::fy_emitter_destroy(self.emitter.as_ptr());
            drop(Box::from_raw(self.out.as_ptr()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_what_is_written() {
        let mut out = Vec::<u8>::new();
        let user: *mut Vec<u8> = &raw mut out;
        let kind = sys::fy_emitter_write_type::fyewt_indent;
        // SAFETY: the vector and the bytes are alive and match.
        unsafe {
            let text = b"abc".as_ptr().cast::<c_char>();
            assert_eq!(collect(ptr::null_mut(), kind, text, 3, user.cast()), 3);
            assert_eq!(collect(ptr::null_mut(), kind, text, 0, user.cast()), 0);
            assert_eq!(collect(ptr::null_mut(), kind, text, -1, user.cast()), -1);
        }
        assert_eq!(out, b"abc");
    }
}
