// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! serde, both ways.

#![cfg(feature = "serde")]
#![allow(
    clippy::zero_sized_map_values,
    clippy::items_after_statements,
    clippy::format_push_string,
    reason = "tests read better so"
)]

use std::collections::{BTreeMap, HashMap};

use fyamloxide::{
    Document, ErrorKind, Node, ParseOptions, from_node, from_reader, from_slice, from_str, to_node,
    to_string, to_writer,
};
use proptest::prelude::*;
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Serialize, Deserialize, Clone)]
struct Unit;

#[derive(Debug, PartialEq, Serialize, Deserialize, Clone)]
struct New(i32);

#[derive(Debug, PartialEq, Serialize, Deserialize, Clone)]
struct Pair(i32, String);

#[derive(Debug, PartialEq, Serialize, Deserialize, Clone)]
enum Choice {
    Nothing,
    One(String),
    Two(u8, bool),
    Named { a: Option<i64>, b: Vec<f64> },
}

#[derive(Debug, PartialEq, Serialize, Deserialize, Clone)]
struct Everything {
    flag: bool,
    small: (i8, i16, i32, i64),
    big: (u8, u16, u32, u64),
    huge: (i128, u128),
    floats: (f32, f64),
    letter: char,
    text: String,
    maybe: Option<String>,
    list: Vec<Option<u8>>,
    map: BTreeMap<String, i32>,
    numbered: BTreeMap<i32, ()>,
    unit: Unit,
    new: New,
    pair: Pair,
    choices: Vec<Choice>,
}

fn everything() -> Everything {
    Everything {
        flag: true,
        small: (i8::MIN, i16::MIN, i32::MIN, i64::MIN),
        big: (u8::MAX, u16::MAX, u32::MAX, u64::MAX),
        huge: (i128::MIN, u128::MAX),
        floats: (0.1, -1e300),
        letter: ':',
        text: "null".into(),
        maybe: None,
        list: vec![Some(1), None],
        map: [("<<".into(), 1), ("- x".into(), 2)].into(),
        numbered: [(1, ()), (-2, ())].into(),
        unit: Unit,
        new: New(-1),
        pair: Pair(2, "two\nlines".into()),
        choices: vec![
            Choice::Nothing,
            Choice::One("Nothing".into()),
            Choice::One(String::new()),
            Choice::Two(1, false),
            Choice::Named {
                a: Some(3),
                b: vec![1.5, f64::INFINITY],
            },
        ],
    }
}

#[test]
fn every_kind_of_value_goes_round() {
    let value = everything();
    let yaml = to_string(&value).unwrap();
    assert_eq!(from_str::<Everything>(&yaml).unwrap(), value, "{yaml}");
    let node = to_node(&value).unwrap();
    assert_eq!(from_node::<Everything>(&node).unwrap(), value);
    let mut written = Vec::new();
    to_writer(&mut written, &value).unwrap();
    assert_eq!(from_slice::<Everything>(&written).unwrap(), value);
    assert_eq!(from_reader::<Everything>(&written[..]).unwrap(), value);
}

#[test]
fn borrows_from_the_document() {
    #[derive(Deserialize)]
    struct Borrowed<'a> {
        name: &'a str,
        raw: &'a [u8],
    }
    let document = Document::parse("name: &n x\nraw: *n\n").unwrap();
    let value: Borrowed<'_> = document.deserialize().unwrap();
    assert_eq!((value.name, value.raw), ("x", &b"x"[..]));
}

#[test]
fn reads_the_forms_that_others_write() {
    assert_eq!(from_str::<Choice>("Nothing").unwrap(), Choice::Nothing);
    assert_eq!(from_str::<Choice>("!Nothing").unwrap(), Choice::Nothing);
    assert_eq!(
        from_str::<Choice>("!One a").unwrap(),
        Choice::One("a".into())
    );
    assert_eq!(
        from_str::<Choice>("One: a").unwrap(),
        Choice::One("a".into())
    );
    assert_eq!(
        from_str::<Choice>("Two: [1, true]").unwrap(),
        Choice::Two(1, true)
    );
    // A string takes any scalar as it is written.
    assert_eq!(from_str::<String>("1.10").unwrap(), "1.10");
    assert_eq!(
        from_str::<Vec<String>>("[true, 0x1F]").unwrap(),
        ["true", "0x1F"]
    );
    assert_eq!(from_str::<Option<String>>("~").unwrap(), None);
    assert_eq!(from_str::<Option<String>>("'~'").unwrap(), Some("~".into()));
    assert_eq!(
        from_str::<u128>("340282366920938463463374607431768211455").unwrap(),
        u128::MAX
    );
    let merged = "base: &b {x: 1, y: 2}\nit:\n  <<: *b\n  y: 3\n";
    let options = ParseOptions::new().merge_keys(true);
    let value: HashMap<String, BTreeMap<String, i32>> =
        options.parse(merged).unwrap().deserialize().unwrap();
    assert_eq!(value["it"], [("x".into(), 1), ("y".into(), 3)].into());
    let _: IgnoredAny = from_str("{a: [1, {b: 2}]}").unwrap();
}

#[test]
fn errors_have_places() {
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Conf {
        #[allow(dead_code)]
        port: u16,
    }
    let at = |input: &str| {
        let error = from_str::<Conf>(input).unwrap_err();
        let at = error.position().unwrap_or_else(|| panic!("{error}"));
        (error.kind(), at.line, at.column)
    };
    assert_eq!(at("port: 70000"), (ErrorKind::Type, 1, 7));
    assert_eq!(at("port: x"), (ErrorKind::Type, 1, 7));
    assert_eq!(at("port: 1\nhost: a\n"), (ErrorKind::Type, 2, 1));
    assert_eq!(at("\n{}"), (ErrorKind::Type, 2, 1));
    assert_eq!(at("port: ["), (ErrorKind::Syntax, 1, 8));
    for input in ["[1, 2, 3]", "[1]"] {
        let error = from_str::<(u8, u8)>(input).unwrap_err();
        assert!(
            error.message().contains("invalid length"),
            "{input}: {error}"
        );
    }
    for wrong in [
        "{a: 1, b: 2}",
        "[1]",
        "Unknown",
        "? [1]\n: 2",
        "Nothing: 3",
        "!One",
        "Two",
    ] {
        assert!(from_str::<Choice>(wrong).is_err(), "{wrong}");
    }
    for wrong in ["One", "Named", "!Two x", "!Named [1]"] {
        assert!(from_str::<Choice>(wrong).is_err(), "{wrong}");
    }
    assert!(from_node::<Node>(&Node::alias("x")).is_err());
    let named = ParseOptions::new().name("c.yaml").parse("port: x").unwrap();
    assert_eq!(
        named.deserialize::<Conf>().unwrap_err().file(),
        Some("c.yaml")
    );
}

#[test]
fn refuses_billion_laughs_through_serde() {
    let mut text = String::from("- &l0 [a, a, a, a, a, a, a, a, a, a]\n");
    for level in 1..=9 {
        let aliases = vec![format!("*l{}", level - 1); 10].join(", ");
        text.push_str(&format!("- &l{level} [{aliases}]\n"));
    }
    let error = from_str::<serde_json::Value>(&text).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Limit);
    assert_eq!(
        from_str::<IgnoredAny>(&text).unwrap_err().kind(),
        ErrorKind::Limit
    );
}

#[test]
fn a_node_is_a_value_of_serde() {
    let text = "a: [1, -1, 1.5, true, null, x, 18446744073709551615]\n";
    let document = Document::parse(text).unwrap();
    let value: serde_json::Value = document.deserialize().unwrap();
    let node: Node = from_str(text).unwrap();
    assert_eq!(&node, document.root());
    assert_eq!(serde_json::to_value(&node).unwrap(), value);
    assert_eq!(serde_json::from_value::<Node>(value).unwrap(), node);
    assert_eq!(to_node(&node).unwrap(), node);
    assert!(to_node(&Node::alias("x")).is_err());
    let huge = Node::from(i128::MAX);
    assert_eq!(to_node(&huge).unwrap().text(), huge.text());
}

#[test]
fn refuses_values_that_make_no_document() {
    struct Deep(usize);
    impl Serialize for Deep {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            if self.0 == 0 {
                serializer.serialize_unit()
            } else {
                serializer.collect_seq([Deep(self.0 - 1)])
            }
        }
    }
    assert_eq!(
        to_string(&Deep(10_000)).unwrap_err().kind(),
        ErrorKind::Limit
    );
    #[derive(Serialize)]
    enum Outer {
        Wrap(Choice),
    }
    let error = to_string(&Outer::Wrap(Choice::One("x".into()))).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Type);
    assert_eq!(
        to_string(&Outer::Wrap(Choice::Nothing)).unwrap(),
        "!Wrap Nothing\n"
    );
    let keys: BTreeMap<Vec<u8>, u8> = [(vec![1], 2)].into();
    let yaml = to_string(&keys).unwrap();
    assert_eq!(
        from_str::<BTreeMap<Vec<u8>, u8>>(&yaml).unwrap(),
        keys,
        "{yaml}"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn strings_maps_and_numbers_go_round(
        value in proptest::collection::btree_map(
            any::<String>(),
            (any::<Vec<Option<String>>>(), any::<i64>(), any::<f64>(), any::<char>()),
            0..6,
        )
    ) {
        type Value = BTreeMap<String, (Vec<Option<String>>, i64, f64, char)>;
        let yaml = to_string(&value).unwrap();
        let read: Value = from_str(&yaml)
            .map_err(|error| TestCaseError::fail(format!("{error} in {yaml:?}")))?;
        prop_assert_eq!(format!("{:?}", read), format!("{:?}", value), "{:?}", yaml);
    }
}

#[test]
fn a_node_takes_what_any_deserializer_gives() {
    use serde::de::IntoDeserializer;
    use serde::de::value::{
        BytesDeserializer, EnumAccessDeserializer, Error, I128Deserializer, MapAccessDeserializer,
        U128Deserializer, UnitDeserializer,
    };

    let node = |value: Result<Node, Error>| value.unwrap();
    let large = I128Deserializer::<Error>::new(i128::MIN);
    assert_eq!(node(Node::deserialize(large)), Node::from(i128::MIN));
    let larger = U128Deserializer::<Error>::new(u128::MAX);
    assert_eq!(
        node(Node::deserialize(larger)).text(),
        Some(&*u128::MAX.to_string())
    );
    let bytes = BytesDeserializer::<Error>::new(b"ab");
    assert_eq!(
        node(Node::deserialize(bytes)),
        Node::sequence([97.into(), 98.into()])
    );
    let unit = UnitDeserializer::<Error>::new();
    assert_eq!(node(Node::deserialize(unit)), Node::null());
    // An enum of another format is a mapping of one entry.
    let entry = std::iter::once(("A", 1)).collect::<BTreeMap<_, _>>();
    let map = MapAccessDeserializer::new(entry.into_deserializer());
    let tagged = EnumAccessDeserializer::new(EnumOf("A", 1));
    let expected = node(Node::deserialize(map));
    assert_eq!(node(Node::deserialize(tagged)), expected);
    // What cannot be a node says what was wanted.
    let error = from_str::<Vec<u8>>("x").unwrap_err();
    assert!(error.message().contains("expected a sequence"), "{error}");

    // Options, newtypes and byte buffers of the type that reads.
    assert_eq!(from_str::<Option<Option<u8>>>("3").unwrap(), Some(Some(3)));
    assert_eq!(from_str::<New>("3").unwrap(), New(3));
    struct Buffer(Vec<u8>);
    impl<'de> Deserialize<'de> for Buffer {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct Visit;
            impl serde::de::Visitor<'_> for Visit {
                type Value = Buffer;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("bytes")
                }
                fn visit_bytes<E>(self, value: &[u8]) -> Result<Buffer, E> {
                    Ok(Buffer(value.to_vec()))
                }
            }
            deserializer.deserialize_byte_buf(Visit)
        }
    }
    assert_eq!(from_str::<Buffer>("ab").unwrap().0, b"ab");
    assert!(from_str::<Buffer>("[1]").is_err());
    assert!(from_str::<u128>("x").is_err());
}

/// An enum of one newtype variant, as another format would give it.
struct EnumOf(&'static str, u8);

impl<'de> serde::de::EnumAccess<'de> for EnumOf {
    type Error = serde::de::value::Error;
    type Variant = Newtype;

    fn variant_seed<V: serde::de::DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), Self::Error> {
        use serde::de::IntoDeserializer;
        let name = seed.deserialize(self.0.into_deserializer())?;
        Ok((name, Newtype(self.1)))
    }
}

struct Newtype(u8);

impl<'de> serde::de::VariantAccess<'de> for Newtype {
    type Error = serde::de::value::Error;

    fn unit_variant(self) -> Result<(), Self::Error> {
        unimplemented!()
    }

    fn newtype_variant_seed<T: serde::de::DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> Result<T::Value, Self::Error> {
        use serde::de::IntoDeserializer;
        seed.deserialize(self.0.into_deserializer())
    }

    fn tuple_variant<V: serde::de::Visitor<'de>>(
        self,
        _: usize,
        _: V,
    ) -> Result<V::Value, Self::Error> {
        unimplemented!()
    }

    fn struct_variant<V: serde::de::Visitor<'de>>(
        self,
        _: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, Self::Error> {
        unimplemented!()
    }
}
