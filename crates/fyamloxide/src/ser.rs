// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! serde: making a tree from a value. Pure Rust.

use std::fmt;

use serde::ser::{self, Serialize};

use crate::document::Document;
use crate::error::{Error, ErrorKind, Result};
use crate::node::{Content, Node};
use crate::options::DEPTH_CEILING;
use crate::schema::{Scalar, Schema};

impl ser::Error for Error {
    fn custom<T: fmt::Display>(message: T) -> Error {
        Error::new(ErrorKind::Type, message.to_string(), None)
    }
}

/// Writes a value as a YAML document.
///
/// ```
/// #[derive(serde::Serialize)]
/// enum Step {
///     Wait,
///     Run(String),
/// }
///
/// let yaml = fyamloxide::to_string(&[Step::Wait, Step::Run("make".into())])?;
/// assert_eq!(yaml, "- Wait\n- !Run make\n");
/// # Ok::<(), fyamloxide::Error>(())
/// ```
///
/// A unit variant of an enum is its name; other variants are their value with
/// the tag `!Variant`.
///
/// # Errors
///
/// The value cannot be a YAML document, or its `Serialize` fails.
pub fn to_string<T: Serialize + ?Sized>(value: &T) -> Result<String> {
    Document::new(to_node(value)?).to_yaml()
}

/// Writes a value as a YAML document to `writer`.
///
/// # Errors
///
/// Writing fails, or as [`to_string`].
pub fn to_writer<T: Serialize + ?Sized>(mut writer: impl std::io::Write, value: &T) -> Result<()> {
    writer
        .write_all(to_string(value)?.as_bytes())
        .map_err(|error| Error::new(ErrorKind::Io, error.to_string(), None))
}

/// Makes the tree of a value.
///
/// # Errors
///
/// The value nests too deep, has two tags on one node, or its `Serialize`
/// fails.
pub fn to_node<T: Serialize + ?Sized>(value: &T) -> Result<Node> {
    value.serialize(Maker { depth: 0 })
}

/// `Node` gives its data, typed by the core schema; tags, styles and comments
/// are not part of it. An alias cannot be serialized: resolve its document
/// first.
impl Serialize for Node {
    fn serialize<S: ser::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self.content() {
            Content::Scalar(_) => match self.resolve(Schema::Core).map_err(ser::Error::custom)? {
                Scalar::Null => serializer.serialize_unit(),
                Scalar::Bool(value) => serializer.serialize_bool(value),
                Scalar::Int(value) => {
                    if let Ok(value) = i64::try_from(value) {
                        serializer.serialize_i64(value)
                    } else if let Ok(value) = u64::try_from(value) {
                        serializer.serialize_u64(value)
                    } else {
                        serializer.serialize_i128(value)
                    }
                }
                Scalar::Float(value) => serializer.serialize_f64(value),
                Scalar::Str(value) => serializer.serialize_str(value),
            },
            Content::Sequence(items) => serializer.collect_seq(items),
            Content::Mapping(entries) => {
                serializer.collect_map(entries.iter().map(|(key, value)| (key, value)))
            }
            Content::Alias(name) => Err(ser::Error::custom(format!(
                "*{name} is not resolved; serialize a resolved document"
            ))),
        }
    }
}

#[derive(Clone, Copy)]
struct Maker {
    /// How many collections the value is in.
    depth: usize,
}

impl Maker {
    fn inner(self) -> Result<Maker> {
        if self.depth >= DEPTH_CEILING {
            let message = format!("the value nests deeper than {DEPTH_CEILING} levels");
            return Err(Error::new(ErrorKind::Limit, message, None));
        }
        Ok(Maker {
            depth: self.depth + 1,
        })
    }

    fn items(self, length: usize, variant: Option<&'static str>) -> Result<Items> {
        Ok(Items {
            maker: self.inner()?,
            // A `Serialize` may claim any length.
            items: Vec::with_capacity(length.min(1024)),
            variant,
        })
    }

    fn entries(self, length: usize, variant: Option<&'static str>) -> Result<Entries> {
        Ok(Entries {
            maker: self.inner()?,
            entries: Vec::with_capacity(length.min(1024)),
            key: None,
            variant,
        })
    }
}

/// Gives a node the tag of an enum variant.
fn tagged(mut node: Node, variant: Option<&str>) -> Result<Node> {
    if let Some(variant) = variant {
        if node.tag().is_some() {
            let message = "an enum directly in an enum variant cannot be written";
            return Err(Error::new(ErrorKind::Type, message, None));
        }
        node.set_tag(Some(&format!("!{variant}")));
    }
    Ok(node)
}

macro_rules! scalars {
    ($($method:ident($type:ty)),+) => {$(
        fn $method(self, value: $type) -> Result<Node> {
            Ok(value.into())
        }
    )+};
}

impl ser::Serializer for Maker {
    type Ok = Node;
    type Error = Error;
    type SerializeSeq = Items;
    type SerializeTuple = Items;
    type SerializeTupleStruct = Items;
    type SerializeTupleVariant = Items;
    type SerializeMap = Entries;
    type SerializeStruct = Entries;
    type SerializeStructVariant = Entries;

    scalars!(
        serialize_bool(bool),
        serialize_i8(i8),
        serialize_i16(i16),
        serialize_i32(i32),
        serialize_i64(i64),
        serialize_i128(i128),
        serialize_u8(u8),
        serialize_u16(u16),
        serialize_u32(u32),
        serialize_u64(u64),
        serialize_f64(f64),
        serialize_str(&str)
    );

    fn serialize_u128(self, value: u128) -> Result<Node> {
        Ok(Node::scalar(value.to_string()))
    }

    fn serialize_f32(self, value: f32) -> Result<Node> {
        // The shortest digits of the f32, not of the f64 nearest to it.
        let number = if value.is_finite() {
            format!("{value:?}").parse().unwrap_or(f64::from(value))
        } else {
            f64::from(value)
        };
        Ok(number.into())
    }

    fn serialize_char(self, value: char) -> Result<Node> {
        Ok(Node::string(value.to_string()))
    }

    fn serialize_bytes(self, value: &[u8]) -> Result<Node> {
        Ok(Node::sequence(value.iter().map(|&byte| byte.into())))
    }

    fn serialize_none(self) -> Result<Node> {
        Ok(Node::null())
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<Node> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<Node> {
        Ok(Node::null())
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<Node> {
        Ok(Node::null())
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Result<Node> {
        Ok(Node::string(variant))
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<Node> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Node> {
        tagged(value.serialize(self.inner()?)?, Some(variant))
    }

    fn serialize_seq(self, length: Option<usize>) -> Result<Items> {
        self.items(length.unwrap_or(0), None)
    }

    fn serialize_tuple(self, length: usize) -> Result<Items> {
        self.items(length, None)
    }

    fn serialize_tuple_struct(self, _name: &'static str, length: usize) -> Result<Items> {
        self.items(length, None)
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        length: usize,
    ) -> Result<Items> {
        self.items(length, Some(variant))
    }

    fn serialize_map(self, length: Option<usize>) -> Result<Entries> {
        self.entries(length.unwrap_or(0), None)
    }

    fn serialize_struct(self, _name: &'static str, length: usize) -> Result<Entries> {
        self.entries(length, None)
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        length: usize,
    ) -> Result<Entries> {
        self.entries(length, Some(variant))
    }
}

#[allow(
    clippy::struct_field_names,
    reason = "they are the items of the sequence being made"
)]
struct Items {
    maker: Maker,
    items: Vec<Node>,
    variant: Option<&'static str>,
}

impl Items {
    fn push<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        self.items.push(value.serialize(self.maker)?);
        Ok(())
    }

    fn finish(self) -> Result<Node> {
        tagged(Node::sequence(self.items), self.variant)
    }
}

macro_rules! sequences {
    ($($trait:ident::$method:ident),+) => {$(
        impl ser::$trait for Items {
            type Ok = Node;
            type Error = Error;

            fn $method<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
                self.push(value)
            }

            fn end(self) -> Result<Node> {
                self.finish()
            }
        }
    )+};
}

sequences!(
    SerializeSeq::serialize_element,
    SerializeTuple::serialize_element,
    SerializeTupleStruct::serialize_field,
    SerializeTupleVariant::serialize_field
);

#[allow(
    clippy::struct_field_names,
    reason = "they are the entries of the mapping being made"
)]
struct Entries {
    maker: Maker,
    entries: Vec<(Node, Node)>,
    /// The key that waits for its value.
    key: Option<Node>,
    variant: Option<&'static str>,
}

impl Entries {
    fn finish(self) -> Result<Node> {
        tagged(Node::mapping(self.entries), self.variant)
    }
}

impl ser::SerializeMap for Entries {
    type Ok = Node;
    type Error = Error;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<()> {
        self.key = Some(key.serialize(self.maker)?);
        Ok(())
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        let key = self
            .key
            .take()
            .ok_or_else(|| <Error as ser::Error>::custom("a value without its key"))?;
        self.entries.push((key, value.serialize(self.maker)?));
        Ok(())
    }

    fn end(self) -> Result<Node> {
        self.finish()
    }
}

macro_rules! structs {
    ($($trait:ident),+) => {$(
        impl ser::$trait for Entries {
            type Ok = Node;
            type Error = Error;

            fn serialize_field<T: Serialize + ?Sized>(
                &mut self,
                key: &'static str,
                value: &T,
            ) -> Result<()> {
                self.entries.push((Node::string(key), value.serialize(self.maker)?));
                Ok(())
            }

            fn end(self) -> Result<Node> {
                self.finish()
            }
        }
    )+};
}

structs!(SerializeStruct, SerializeStructVariant);
