// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! serde: reading values from a document. Pure Rust, over a checked tree.

use std::fmt;

use serde::de::{
    self, DeserializeOwned, DeserializeSeed, EnumAccess, Expected, IntoDeserializer, MapAccess,
    SeqAccess, Unexpected, VariantAccess, Visitor,
};
use serde::{Deserialize, forward_to_deserialize_any};

use crate::document::Document;
use crate::error::{Error, ErrorKind, Result};
use crate::node::{Content, Node};
use crate::options::ParseOptions;
use crate::resolve::{Analysis, Budget, is_core_tag};
use crate::schema::Scalar;

impl de::Error for Error {
    fn custom<T: fmt::Display>(message: T) -> Error {
        Error::new(ErrorKind::Type, message.to_string(), None)
    }
}

/// Reads a value from the one document of a text.
///
/// ```
/// #[derive(serde::Deserialize)]
/// struct Server {
///     host: String,
///     port: u16,
/// }
///
/// let server: Server = fyamloxide::from_str("host: localhost\nport: 80\n")?;
/// assert_eq!((server.host.as_str(), server.port), ("localhost", 80));
///
/// let error = fyamloxide::from_str::<Server>("host: a\nport: many\n").err().unwrap();
/// assert_eq!(error.position().map(|at| at.line), Some(2));
/// # Ok::<(), fyamloxide::Error>(())
/// ```
///
/// Aliases, merge keys and the limits are those of
/// [`ParseOptions::new`]; use [`ParseOptions`] and [`Document::deserialize`]
/// for others.
///
/// An enum is a string for a unit variant, and otherwise a value with the tag
/// `!Variant`, or a mapping of one entry from the variant to its value.
///
/// # Errors
///
/// The text cannot be parsed, or does not fit the type.
pub fn from_str<T: DeserializeOwned>(input: &str) -> Result<T> {
    ParseOptions::new().parse(input)?.deserialize()
}

/// As [`from_str`], for bytes that must be UTF-8.
///
/// # Errors
///
/// As [`from_str`].
pub fn from_slice<T: DeserializeOwned>(input: &[u8]) -> Result<T> {
    ParseOptions::new().parse_slice(input)?.deserialize()
}

/// As [`from_str`], reading no more than the limit on the input from `reader`.
///
/// # Errors
///
/// Reading fails, or as [`from_str`].
pub fn from_reader<T: DeserializeOwned>(reader: impl std::io::Read) -> Result<T> {
    let limit = ParseOptions::new().limits.max_input_bytes;
    let mut bytes = Vec::new();
    // One byte more than the limit shows that it is passed, which the parser
    // then reports.
    let mut bounded = std::io::Read::take(reader, (limit as u64).saturating_add(1));
    std::io::Read::read_to_end(&mut bounded, &mut bytes)
        .map_err(|error| Error::new(ErrorKind::Io, error.to_string(), None))?;
    from_slice(&bytes)
}

/// Reads a value from a node that needs no document: it has no aliases to
/// anchors outside it. Strings can borrow from the node.
///
/// # Errors
///
/// The node does not pass [`Document::validate`] with the default options, or
/// does not fit the type.
pub fn from_node<'de, T: Deserialize<'de>>(node: &'de Node) -> Result<T> {
    deserialize(node, &ParseOptions::new())
}

fn deserialize<'de, T: Deserialize<'de>>(node: &'de Node, options: &ParseOptions) -> Result<T> {
    let analysis = Analysis::new(node, options, &mut Budget::default())?;
    T::deserialize(Reader {
        analysis: &analysis,
        node,
        tag_taken: false,
    })
}

impl Document {
    /// Reads a value from the document, typed by its schema, with aliases and
    /// merge keys followed. Strings can borrow from the document.
    ///
    /// # Errors
    ///
    /// The document does not pass [`Document::validate`], or does not fit the
    /// type.
    pub fn deserialize<'de, T: Deserialize<'de>>(&'de self) -> Result<T> {
        deserialize(self.root(), self.options())
            .map_err(|error| error.in_file(self.options().name.as_ref()))
    }
}

/// The deserializer of one node.
#[derive(Clone, Copy)]
struct Reader<'de, 'c, 'o> {
    analysis: &'c Analysis<'de, 'o>,
    node: &'de Node,
    /// The tag of the node named an enum variant and has been read.
    tag_taken: bool,
}

impl<'de, 'c, 'o> Reader<'de, 'c, 'o> {
    fn child(self, node: &'de Node) -> Reader<'de, 'c, 'o> {
        Reader {
            analysis: self.analysis,
            node,
            tag_taken: false,
        }
    }

    /// The node itself: what an alias stands for.
    fn target(self) -> &'de Node {
        self.analysis.follow(self.node)
    }

    fn scalar(node: &'de Node, options: &ParseOptions) -> Result<Scalar<'de>> {
        node.resolve(options.schema)
    }

    fn value(self) -> Result<Option<Scalar<'de>>> {
        let node = self.target();
        match node.content() {
            Content::Scalar(_) => Reader::scalar(node, self.analysis.options()).map(Some),
            _ => Ok(None),
        }
    }

    /// Puts the position of the node on an error that has none.
    fn placed<T>(self, result: Result<T>) -> Result<T> {
        result.map_err(|error| error.at(self.node.position()))
    }

    fn visit_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let node = self.target();
        match node.content() {
            Content::Scalar(_) => match Reader::scalar(node, self.analysis.options())? {
                Scalar::Null => visitor.visit_unit(),
                Scalar::Bool(value) => visitor.visit_bool(value),
                Scalar::Int(value) => {
                    if let Ok(value) = u64::try_from(value) {
                        visitor.visit_u64(value)
                    } else if let Ok(value) = i64::try_from(value) {
                        visitor.visit_i64(value)
                    } else {
                        visitor.visit_i128(value)
                    }
                }
                Scalar::Float(value) => visitor.visit_f64(value),
                Scalar::Str(value) => visitor.visit_borrowed_str(value),
            },
            Content::Sequence(items) => {
                let mut access = Items {
                    reader: self,
                    items: items.iter(),
                };
                let value = visitor.visit_seq(&mut access)?;
                match access.items.len() {
                    0 => Ok(value),
                    _ => Err(de::Error::invalid_length(items.len(), &"fewer items")),
                }
            }
            Content::Mapping(_) => {
                let entries = self.analysis.entries(node)?;
                visitor.visit_map(Entries {
                    reader: self,
                    entries: entries.into_iter(),
                    value: None,
                })
            }
            // The analysis follows every alias.
            Content::Alias(name) => Err(Error::new(
                ErrorKind::Alias,
                format!("*{name} is not resolved"),
                None,
            )),
        }
    }

    /// The text of a scalar that is not null, for a string.
    fn text(self) -> Result<Option<&'de str>> {
        Ok(match self.value()? {
            Some(Scalar::Null) | None => None,
            Some(_) => self.target().text(),
        })
    }
}

macro_rules! strings {
    ($($method:ident),+) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            self.placed(match self.text() {
                // Any scalar is its text when a string is asked for, so that
                // `version: 1.10` stays "1.10".
                Ok(Some(text)) => visitor.visit_borrowed_str(text),
                Ok(None) => self.visit_any(visitor),
                Err(error) => Err(error),
            })
        }
    )+};
}

impl<'de> de::Deserializer<'de> for Reader<'de, '_, '_> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.placed(self.visit_any(visitor))
    }

    strings!(
        deserialize_char,
        deserialize_str,
        deserialize_string,
        deserialize_identifier
    );

    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.placed(match self.target().text() {
            Some(text) => visitor.visit_borrowed_bytes(text.as_bytes()),
            None => self.visit_any(visitor),
        })
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.deserialize_bytes(visitor)
    }

    fn deserialize_u128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        // Beyond i128 an integer resolves as a string of its digits.
        let large = match self.value() {
            Ok(Some(Scalar::Str(text))) if self.target().is_plain() => text.parse::<u128>().ok(),
            _ => None,
        };
        self.placed(match large {
            Some(value) => visitor.visit_u128(value),
            None => self.visit_any(visitor),
        })
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.placed(match self.value() {
            Ok(Some(Scalar::Null)) => visitor.visit_none(),
            Ok(_) => visitor.visit_some(self),
            Err(error) => Err(error),
        })
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value> {
        self.placed(visitor.visit_newtype_struct(self))
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        let node = self.target();
        let tag = node
            .tag()
            .filter(|tag| !self.tag_taken && !is_core_tag(tag));
        if let Some(tag) = tag {
            return self.placed(visitor.visit_enum(Variant {
                name: tag.strip_prefix('!').unwrap_or(tag),
                value: Some(Reader {
                    tag_taken: true,
                    ..self
                }),
            }));
        }
        let result = match node.content() {
            Content::Scalar(text) => visitor.visit_enum(Variant {
                name: text,
                value: None,
            }),
            Content::Mapping(_) => {
                self.analysis
                    .entries(node)
                    .and_then(|entries| match entries.as_slice() {
                        [(key, value)] => match self.analysis.follow(key).text() {
                            Some(name) => visitor.visit_enum(Variant {
                                name,
                                value: Some(self.child(value)),
                            }),
                            None => {
                                Err(de::Error::invalid_type(Unexpected::Map, &"a variant name"))
                            }
                        },
                        _ => Err(de::Error::invalid_value(
                            Unexpected::Map,
                            &"a mapping of one entry",
                        )),
                    })
            }
            _ => Err(de::Error::invalid_type(Unexpected::Seq, &"an enum")),
        };
        self.placed(result)
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        // The analysis has already checked what is skipped.
        visitor.visit_unit()
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 f32 f64 unit unit_struct seq tuple
        tuple_struct map struct
    }
}

struct Items<'de, 'c, 'o> {
    reader: Reader<'de, 'c, 'o>,
    items: std::slice::Iter<'de, Node>,
}

impl<'de> SeqAccess<'de> for Items<'de, '_, '_> {
    type Error = Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>> {
        let Some(item) = self.items.next() else {
            return Ok(None);
        };
        let reader = self.reader.child(item);
        reader.placed(seed.deserialize(reader)).map(Some)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.items.len())
    }
}

#[allow(
    clippy::struct_field_names,
    reason = "they are the entries of the mapping being read"
)]
struct Entries<'de, 'c, 'o> {
    reader: Reader<'de, 'c, 'o>,
    entries: std::vec::IntoIter<(&'de Node, &'de Node)>,
    value: Option<&'de Node>,
}

impl<'de> MapAccess<'de> for Entries<'de, '_, '_> {
    type Error = Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>> {
        let Some((key, value)) = self.entries.next() else {
            return Ok(None);
        };
        self.value = Some(value);
        let reader = self.reader.child(key);
        reader.placed(seed.deserialize(reader)).map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value> {
        let value = self
            .value
            .take()
            .ok_or_else(|| <Error as de::Error>::custom("a value without its key"))?;
        let reader = self.reader.child(value);
        reader.placed(seed.deserialize(reader))
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.entries.len())
    }
}

/// An enum: its name, and what holds its content.
struct Variant<'de, 'c, 'o> {
    name: &'de str,
    value: Option<Reader<'de, 'c, 'o>>,
}

impl<'de, 'c, 'o> EnumAccess<'de> for Variant<'de, 'c, 'o> {
    type Error = Error;
    type Variant = Variant<'de, 'c, 'o>;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Variant<'de, 'c, 'o>)> {
        let name = seed.deserialize(self.name.into_deserializer())?;
        Ok((name, self))
    }
}

/// The error for a unit variant where another kind is wanted.
fn without_value<T>(expected: &dyn Expected) -> Result<T> {
    Err(de::Error::invalid_type(Unexpected::UnitVariant, expected))
}

impl<'de> VariantAccess<'de> for Variant<'de, '_, '_> {
    type Error = Error;

    fn unit_variant(self) -> Result<()> {
        match self.value {
            Some(reader) => reader.placed(<()>::deserialize(reader)),
            None => Ok(()),
        }
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value> {
        match self.value {
            Some(reader) => reader.placed(seed.deserialize(reader)),
            None => without_value(&"a value"),
        }
    }

    fn tuple_variant<V: Visitor<'de>>(self, _length: usize, visitor: V) -> Result<V::Value> {
        match self.value {
            Some(reader) => reader.placed(reader.visit_any(visitor)),
            None => without_value(&"a sequence"),
        }
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        match self.value {
            Some(reader) => reader.placed(reader.visit_any(visitor)),
            None => without_value(&"a mapping"),
        }
    }
}

/// `Node` keeps the data of what it is read from, not tags, styles or
/// comments: serde has no place for them. [`Document::parse`] keeps them.
impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: de::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Node, D::Error> {
        deserializer.deserialize_any(Build)
    }
}

struct Build;

impl<'de> Visitor<'de> for Build {
    type Value = Node;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a YAML value")
    }

    fn visit_bool<E>(self, value: bool) -> std::result::Result<Node, E> {
        Ok(value.into())
    }

    fn visit_i64<E>(self, value: i64) -> std::result::Result<Node, E> {
        Ok(value.into())
    }

    fn visit_i128<E>(self, value: i128) -> std::result::Result<Node, E> {
        Ok(value.into())
    }

    fn visit_u64<E>(self, value: u64) -> std::result::Result<Node, E> {
        Ok(value.into())
    }

    fn visit_u128<E>(self, value: u128) -> std::result::Result<Node, E> {
        Ok(Node::scalar(value.to_string()))
    }

    fn visit_f64<E>(self, value: f64) -> std::result::Result<Node, E> {
        Ok(value.into())
    }

    fn visit_str<E>(self, value: &str) -> std::result::Result<Node, E> {
        Ok(value.into())
    }

    fn visit_bytes<E>(self, value: &[u8]) -> std::result::Result<Node, E> {
        Ok(Node::sequence(value.iter().map(|&byte| byte.into())))
    }

    fn visit_none<E>(self) -> std::result::Result<Node, E> {
        Ok(Node::null())
    }

    fn visit_unit<E>(self) -> std::result::Result<Node, E> {
        Ok(Node::null())
    }

    fn visit_some<D: de::Deserializer<'de>>(self, value: D) -> std::result::Result<Node, D::Error> {
        Node::deserialize(value)
    }

    fn visit_newtype_struct<D: de::Deserializer<'de>>(
        self,
        value: D,
    ) -> std::result::Result<Node, D::Error> {
        Node::deserialize(value)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut access: A) -> std::result::Result<Node, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = access.next_element()? {
            items.push(item);
        }
        Ok(Node::sequence(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> std::result::Result<Node, A::Error> {
        let mut entries = Vec::new();
        while let Some(entry) = access.next_entry()? {
            entries.push(entry);
        }
        Ok(Node::mapping(entries))
    }

    fn visit_enum<A: EnumAccess<'de>>(self, access: A) -> std::result::Result<Node, A::Error> {
        let (name, variant) = access.variant::<Node>()?;
        let value = variant.newtype_variant::<Node>()?;
        Ok(Node::mapping([(name, value)]))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde::Serialize;

    use super::*;
    use crate::ser::to_node;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    enum Choice {
        Nothing,
        One(String),
        Two(u8, bool),
        Named { a: Option<i64> },
    }

    /// Values go to a tree and back without libfyaml, so miri runs this.
    #[test]
    fn values_go_round_through_a_tree() {
        let value: BTreeMap<String, Vec<Choice>> = [(
            "k".into(),
            vec![
                Choice::Nothing,
                Choice::One("x".into()),
                Choice::Two(2, true),
                Choice::Named { a: None },
            ],
        )]
        .into();
        let node = to_node(&value).unwrap();
        assert_eq!(
            from_node::<BTreeMap<String, Vec<Choice>>>(&node).unwrap(),
            value
        );
        assert_eq!(
            from_node::<Node>(&node)
                .unwrap()
                .get("k")
                .and_then(Node::as_sequence)
                .map(<[Node]>::len),
            Some(4)
        );
    }

    #[test]
    fn aliases_of_a_tree_are_followed() {
        let mut target = Node::string("x");
        target.set_anchor(Some("a"));
        let node = Node::sequence([target, Node::alias("a")]);
        assert_eq!(from_node::<(&str, &str)>(&node).unwrap(), ("x", "x"));
        assert!(from_node::<Vec<u8>>(&node).is_err());
    }
}
