// SPDX-FileCopyrightText: 2026 Progmasoft <support@progmasoft.com>
// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! What the parser and the emitter share: the diagnostic object of libfyaml
//! and the reading of its strings.

use std::ffi::{CStr, c_char, c_void};
use std::ptr::{self, NonNull};

use fyamloxide_sys as sys;

/// The bytes of a libfyaml string of a length.
///
/// # Safety
///
/// `text` is null, or points to `length` bytes that live and stay unchanged
/// for `'a`.
pub(crate) unsafe fn bytes<'a>(text: *const c_char, length: usize) -> &'a [u8] {
    if text.is_null() || length == 0 {
        return &[];
    }
    // SAFETY: the caller gives a pointer to `length` bytes that live for 'a.
    unsafe { std::slice::from_raw_parts(text.cast::<u8>(), length) }
}

/// The text of a NUL-terminated libfyaml string, with what is not UTF-8
/// replaced.
///
/// # Safety
///
/// `text` is null, or a NUL-terminated string.
pub(crate) unsafe fn lossy(text: *const c_char) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: the caller gives a NUL-terminated string.
    Some(
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned(),
    )
}

/// Discards the text libfyaml would print; errors are collected instead.
unsafe extern "C" fn discard(
    _diag: *mut sys::fy_diag,
    _user: *mut c_void,
    _text: *const c_char,
    _length: usize,
) {
}

/// The first error a [`Diag`] collected.
pub(crate) struct DiagError {
    pub(crate) message: String,
    /// The token the error is at, or null.
    pub(crate) token: *mut sys::fy_token,
    /// The line, from 1, when libfyaml says.
    pub(crate) line: Option<usize>,
    /// The column, from 1, when libfyaml says.
    pub(crate) column: Option<usize>,
}

/// A diagnostic object of libfyaml that collects errors and prints nothing.
/// It holds one reference, released when it is dropped.
pub(crate) struct Diag(NonNull<sys::fy_diag>);

impl Diag {
    /// `None` when libfyaml cannot allocate it.
    pub(crate) fn new() -> Option<Diag> {
        // SAFETY: fy_diag_cfg is plain data for which all zeroes is valid;
        // fy_diag_cfg_default fills it, and fy_diag_create copies it.
        let diag = unsafe {
            let mut config: sys::fy_diag_cfg = std::mem::zeroed();
            sys::fy_diag_cfg_default(&raw mut config);
            config.fp = ptr::null_mut();
            config.output_fn = Some(discard);
            sys::fy_diag_create(&raw const config)
        };
        let diag = Diag(NonNull::new(diag)?);
        // SAFETY: the object was just created and is alive.
        unsafe { sys::fy_diag_set_collect_errors(diag.as_ptr(), true) };
        Some(diag)
    }

    pub(crate) fn as_ptr(&self) -> *mut sys::fy_diag {
        self.0.as_ptr()
    }

    /// The first error collected.
    pub(crate) fn first_error(&self) -> Option<DiagError> {
        let mut iterator: *mut c_void = ptr::null_mut();
        // SAFETY: the diagnostic object is alive; the iterator starts at null.
        let error = unsafe { sys::fy_diag_errors_iterate(self.as_ptr(), &raw mut iterator) };
        // SAFETY: the error belongs to the diagnostic object, which outlives
        // this call, and is only read.
        let error = unsafe { error.as_ref() }?;
        // SAFETY: the message is null or a string the error owns.
        let message = unsafe { lossy(error.msg) };
        Some(DiagError {
            message: message.unwrap_or_else(|| "the YAML is malformed".to_owned()),
            token: error.fyt,
            line: usize::try_from(error.line).ok().filter(|&line| line > 0),
            column: usize::try_from(error.column)
                .ok()
                .filter(|&column| column > 0),
        })
    }
}

impl Drop for Diag {
    fn drop(&mut self) {
        // `fy_diag_unref` would free the object but not the errors it has
        // collected, which `fy_diag_destroy` frees before it gives up the
        // reference.
        // SAFETY: this value owns one reference and releases it once. The
        // parser or emitter that holds another one is destroyed first.
        unsafe { sys::fy_diag_destroy(self.as_ptr()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_strings_of_a_length() {
        let text = *b"abc\0d";
        // SAFETY: the pointer and length are those of `text`, or null.
        unsafe {
            assert_eq!(bytes(text.as_ptr().cast(), 5), text);
            assert_eq!(bytes(text.as_ptr().cast(), 0), b"");
            assert_eq!(bytes(ptr::null(), 3), b"");
            assert_eq!(lossy(text.as_ptr().cast()).as_deref(), Some("abc"));
            assert_eq!(lossy(ptr::null()), None);
            assert_eq!(lossy(c"\xff".as_ptr()).as_deref(), Some("\u{fffd}"));
            discard(ptr::null_mut(), ptr::null_mut(), ptr::null(), 0);
        }
    }
}
