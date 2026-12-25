// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! YAML through [libfyaml](https://github.com/pantoniou/libfyaml): documents
//! with positions and comments, emitting, limits against hostile input, and
//! serde behind the `serde` feature.
//!
//! libfyaml reads and writes the text; the documents are trees of Rust values
//! that own their data, so nothing borrows from the C library.
//!
//! ```
//! use fyamloxide::Document;
//!
//! let document = Document::parse("greeting: hello\ncount: 3\n")?;
//! assert_eq!(document.root().get("greeting").and_then(|node| node.as_str()), Some("hello"));
//! assert_eq!(document.root().get("count").and_then(|node| node.as_i64()), Some(3));
//!
//! let error = Document::parse("a: [1, 2\n").unwrap_err();
//! assert_eq!(error.position().map(|at| at.line), Some(2));
//! # Ok::<(), fyamloxide::Error>(())
//! ```
//!
//! Every input is checked against [`Limits`]; aliases are counted, not
//! expanded, so a "billion laughs" is refused at once.

#![deny(missing_docs, unsafe_op_in_unsafe_fn)]

mod comments;
#[cfg(feature = "serde")]
mod de;
mod document;
mod emit;
mod error;
mod ffi;
mod node;
mod options;
mod parse;
mod resolve;
mod schema;
#[cfg(feature = "serde")]
mod ser;
mod tree;
mod write;

#[cfg(feature = "serde")]
pub use de::{from_node, from_reader, from_slice, from_str};
pub use document::{Document, Documents, parse_all, to_yaml_all};
pub use error::{Error, ErrorKind, Position, Result, Span};
pub use node::{Comments, Content, Node, NodeIndex, Style};
pub use options::{CollectionStyle, EmitOptions, Limits, ParseOptions};
pub use schema::{Scalar, Schema};
#[cfg(feature = "serde")]
pub use ser::{to_node, to_string, to_writer};

/// The version of the libfyaml that is built in.
pub const LIBFYAML_VERSION: &str = fyamloxide_sys::LIBFYAML_VERSION;

#[cfg(test)]
mod tests {
    use super::*;

    /// The types that hold no libfyaml object can go from thread to thread and
    /// be shared. [`Documents`] holds a parser and is neither, which
    /// `tests/ui` checks.
    #[test]
    fn values_are_send_and_sync() {
        fn both<T: Send + Sync + 'static>() {}
        both::<Document>();
        both::<Node>();
        both::<Error>();
        both::<ParseOptions>();
        both::<EmitOptions>();
        both::<Limits>();
        both::<Scalar<'static>>();
    }
}

/// The examples of the README, run as documentation tests.
#[cfg(all(doctest, feature = "serde"))]
#[doc = include_str!("../../../README.md")]
struct Readme;
