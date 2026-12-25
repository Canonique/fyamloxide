// SPDX-FileCopyrightText: 2026 Progmasoft <support@progmasoft.com>
// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! Raw bindings of [libfyaml](https://github.com/pantoniou/libfyaml), a YAML
//! library in C.
//!
//! libfyaml is built from the source in this package by its own `CMake`
//! project and linked as a static library. The bindings are libfyaml's core
//! API (`libfyaml-core.h` and the document builder), without the functions
//! that take a `va_list`. They are committed, so no libclang is needed to
//! build.
//!
//! The safe crate, [`fyamloxide`](https://github.com/Canonique/fyamloxide),
//! is built on these.
//!
//! Everything here is `unsafe` to call, with the rules of the C API: see
//! libfyaml's headers, which are in the package under `libfyaml/include/`.

#![no_std]

// What bindgen wrote: the lints for code written by hand do not apply to it.
#[allow(
    clippy::all,
    clippy::pedantic,
    clippy::undocumented_unsafe_blocks,
    missing_docs,
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals
)]
#[rustfmt::skip]
mod bindings;

pub use bindings::*;

#[cfg(test)]
#[allow(clippy::too_many_lines)]
#[rustfmt::skip]
mod symbols;

/// The version of libfyaml that is built in.
pub const LIBFYAML_VERSION: &str = "1.0.0-rc2";

/// The type of an event of the parser, `fy_event_type::FYET_NONE` when `event`
/// is null. libfyaml declares this function `static inline`, so it is written
/// here: the type is the first member of the struct.
///
/// # Safety
///
/// `event` is null or points to an event the parser returned and that has not
/// been freed.
#[must_use]
pub unsafe fn fy_event_get_type(event: *const fy_event) -> fy_event_type::Type {
    if event.is_null() {
        return fy_event_type::FYET_NONE;
    }
    // SAFETY: the caller's event is alive, and `type` is at offset 0 of it
    // (src/layout.c asserts the size of the enum).
    unsafe { event.cast::<fy_event_type::Type>().read() }
}

unsafe extern "C" {
    /// The C library's `free`, for the strings libfyaml allocates for the
    /// caller, such as the path of `fy_node_get_path`. The same C library is
    /// linked into both.
    pub fn free(pointer: *mut core::ffi::c_void);
}

// The numbers src/layout.c asserts of the C structs.
const _: () = {
    use core::mem::{offset_of, size_of};
    const P: usize = size_of::<usize>();
    assert!(size_of::<fy_parse_cfg>() == 4 * P);
    assert!(offset_of!(fy_parse_cfg, flags) == P);
    assert!(offset_of!(fy_parse_cfg, diag) == 3 * P);
    assert!(size_of::<fy_document_builder_cfg>() == 6 * P);
    assert!(offset_of!(fy_document_builder_cfg, diag) == 5 * P);
    assert!(size_of::<fy_emitter_cfg>() == 4 * P);
    assert!(offset_of!(fy_emitter_cfg, output) == P);
    assert!(offset_of!(fy_emitter_cfg, diag) == 3 * P);
    assert!(size_of::<fy_diag_cfg>() == if P == 8 { 56 } else { 40 });
    assert!(offset_of!(fy_diag_cfg, output_fn) == P);
    assert!(offset_of!(fy_diag_cfg, level) == 3 * P);
    assert!(offset_of!(fy_diag_error, msg) == 8 + P);
    assert!(offset_of!(fy_diag_error, line) == 8 + 3 * P);
    assert!(offset_of!(fy_diag_error, column) == 12 + 3 * P);
    assert!(size_of::<fy_mark>() == P + 8);
    assert!(offset_of!(fy_mark, line) == P);
    assert!(size_of::<fy_parse_cfg_flags::Type>() == 4);
    assert!(size_of::<fy_emitter_cfg_flags::Type>() == 4);
    assert!(size_of::<fy_node_type::Type>() == 4);
    assert!(size_of::<fy_node_style::Type>() == 4);
    assert!(size_of::<fy_event_type::Type>() == 4);
    assert!(size_of::<fy_comment_placement::Type>() == 4);
};

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" {
        // Defined in layout_all.c.
        fn fyamloxide_layout(index: usize, align: *mut usize) -> usize;
    }

    #[test]
    fn struct_layouts_match_the_c_compiler() {
        for (index, &(name, size, align)) in symbols::layouts().iter().enumerate() {
            let mut c_align = 0;
            // SAFETY: the function only writes to `c_align`, which is alive.
            let c_size = unsafe { fyamloxide_layout(index, &raw mut c_align) };
            assert_eq!((size, align), (c_size, c_align), "struct {name}");
        }
    }

    #[test]
    fn every_bound_function_is_in_the_library() {
        // Taking the addresses makes the linker resolve every symbol.
        let symbols = core::hint::black_box(symbols::symbols());
        assert!(symbols.iter().all(|symbol| !symbol.is_null()));
    }

    #[test]
    fn the_built_library_is_the_named_version() {
        // SAFETY: the function returns a static NUL-terminated string.
        let version = unsafe { core::ffi::CStr::from_ptr(fy_library_version()) };
        // The library reports the version without the release candidate.
        let version = version.to_str().unwrap();
        assert!(LIBFYAML_VERSION.starts_with(version), "{version}");
        assert!(env!("CARGO_PKG_VERSION").ends_with(&["+libfyaml.", LIBFYAML_VERSION].concat()));
    }
}
