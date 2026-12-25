// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! Input made to break a parser ends in an error, quickly.

#![allow(
    clippy::format_push_string,
    clippy::format_collect,
    clippy::assert_is_empty,
    reason = "tests read better so"
)]

use std::time::{Duration, Instant};

use fyamloxide::{Document, ErrorKind, Limits, Node, ParseOptions, parse_all};

fn quickly<T>(work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = work();
    // Generous: sanitizers and Valgrind slow the tests down many times.
    assert!(
        start.elapsed() < Duration::from_secs(120),
        "{:?}",
        start.elapsed()
    );
    result
}

/// Each of `levels` sequences holds `width` aliases of the one before.
fn billion_laughs(levels: usize, width: usize) -> String {
    let mut text = String::from("l0: &l0 [lol, lol, lol, lol, lol, lol, lol, lol, lol, lol]\n");
    for level in 1..=levels {
        let aliases = vec![format!("*l{}", level - 1); width].join(", ");
        text.push_str(&format!("l{level}: &l{level} [{aliases}]\n"));
    }
    text
}

#[test]
fn refuses_billion_laughs() {
    let text = billion_laughs(9, 10);
    assert!(text.len() < 1000);
    let error = quickly(|| Document::parse(&text).unwrap_err());
    assert_eq!(error.kind(), ErrorKind::Limit, "{error}");
    assert!(error.position().is_some());
    let merge = ParseOptions::new().merge_keys(true);
    assert_eq!(
        quickly(|| merge.parse(&text).unwrap_err()).kind(),
        ErrorKind::Limit
    );
}

#[test]
fn refuses_laughs_made_of_merge_keys() {
    let mut text = String::from("m0: &m0 {a: 1, b: 2, c: 3, d: 4}\n");
    for level in 1..=30 {
        let below = format!("*m{}", level - 1);
        let all = vec![below; 10].join(", ");
        text.push_str(&format!(
            "m{level}: &m{level}\n  <<: [{all}]\n  k{level}: v\n"
        ));
    }
    let options = ParseOptions::new().merge_keys(true);
    let error = quickly(|| options.parse(&text).unwrap_err());
    assert_eq!(error.kind(), ErrorKind::Limit, "{error}");
}

#[test]
fn refuses_deep_nesting_without_recursing_into_it() {
    for open in ["[", "{a: ", "- ", "? ", "a: {b: ["] {
        let text = open.repeat(200_000);
        let error = quickly(|| Document::parse(&text).unwrap_err());
        assert!(
            matches!(error.kind(), ErrorKind::Limit | ErrorKind::Syntax),
            "{open}: {error}"
        );
    }
    let indented: String = (0..2000)
        .map(|depth| format!("{}a:\n", " ".repeat(depth)))
        .collect();
    let error = quickly(|| Document::parse(&indented).unwrap_err());
    assert_eq!(error.kind(), ErrorKind::Limit, "{error}");
}

#[test]
fn the_depth_limit_cannot_be_set_past_what_is_safe() {
    let mut limits = Limits::default();
    limits.max_depth = usize::MAX;
    let text = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let options = ParseOptions::new().limits(limits);
    let error = quickly(|| options.parse(&text).unwrap_err());
    assert_eq!(error.kind(), ErrorKind::Limit, "{error}");
}

#[test]
fn limits_the_size() {
    let mut limits = Limits::default();
    limits.max_nodes = 100;
    limits.max_documents = 3;
    let options = ParseOptions::new().limits(limits);
    let many = "- a\n".repeat(200);
    assert_eq!(options.parse(&many).unwrap_err().kind(), ErrorKind::Limit);
    let documents = "--- a\n".repeat(4);
    assert_eq!(
        options.parse_all(&documents).unwrap_err().kind(),
        ErrorKind::Limit
    );
    let mut limits = Limits::default();
    limits.max_input_bytes = 8;
    let options = ParseOptions::new().limits(limits);
    assert_eq!(
        options.parse("a: 123456789").unwrap_err().kind(),
        ErrorKind::Limit
    );
}

#[test]
fn takes_long_scalars_and_wide_collections() {
    let long = "x".repeat(2 << 20);
    for text in [
        long.clone(),
        format!("'{long}'"),
        format!("|\n  {long}\n"),
        format!("k: {long}"),
    ] {
        let document = quickly(|| Document::parse(&text).unwrap());
        quickly(|| document.to_yaml().unwrap());
    }
    let wide: String = (0..50_000).map(|key| format!("k{key}: {key}\n")).collect();
    let document = quickly(|| Document::parse(&wide).unwrap());
    assert_eq!(
        document.root().get("k49999").and_then(Node::as_i64),
        Some(49999)
    );
    let anchors: String = (0..20_000)
        .map(|key| format!("- &a{key} {key}\n- *a{key}\n"))
        .collect();
    quickly(|| Document::parse(&anchors).unwrap());
}

#[test]
fn refuses_what_is_not_utf8() {
    for bytes in [
        &b"a: \xff\n"[..],
        b"\xff\xfea\x00",
        b"a: \xc0\xaf",
        b"\"\\x41\xed\xa0\x80\"",
    ] {
        let error = ParseOptions::new().parse_slice(bytes).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Encoding, "{bytes:?}: {error}");
        assert!(error.position().is_some());
    }
    // An escape cannot make invalid text either.
    for escape in ["\"\\xff\"", "\"\\uD800\"", "\"\\U00110000\""] {
        match Document::parse(escape) {
            Ok(document) => assert!(document.root().text().is_some()),
            Err(error) => assert!(!error.message().is_empty()),
        }
    }
}

#[test]
fn reads_nul_bytes_as_part_of_the_text_or_refuses_them() {
    for text in [
        "a\u{0}b: 1",
        "a: \"x\u{0}y\"",
        "a: x\u{0}\nb: 2",
        "\u{0}",
        "a: 1\u{0}b: 2",
    ] {
        // Nothing after a NUL may be lost silently.
        if let Ok(document) = Document::parse(text) {
            let json = document.to_json().unwrap();
            assert!(json.contains("\\u0000"), "{text:?} read as {json}");
        }
    }
    let escaped = Document::parse("\"a\\0b\"").unwrap();
    assert_eq!(escaped.root().as_str(), Some("a\u{0}b"));
    assert_eq!(
        Document::parse(&escaped.to_yaml().unwrap()).unwrap(),
        escaped
    );
}

#[test]
fn survives_malformed_input() {
    let malformed = [
        "[",
        "]",
        "{",
        "}",
        "a: b: c",
        "- a\nb: 1",
        "'",
        "\"",
        "\"\\q\"",
        "&",
        "*",
        "!<",
        "%YAML",
        "%TAG !",
        "? :\n :",
        "a:\n\tb: 1",
        "--- ---",
        "|2\n a",
        "@",
        "`",
        "a: [1,,]",
        "!e!x y",
    ];
    for text in malformed {
        match parse_all(text) {
            Ok(_) => {}
            Err(error) => {
                assert!(!error.message().is_empty(), "{text:?}");
                assert!(
                    error.position().is_some_and(|at| at.offset <= text.len()),
                    "{text:?}"
                );
            }
        }
    }
}

/// libfyaml 1.0.0-rc2 refuses a block sequence that ends with an empty entry
/// inside a block mapping, which YAML allows. This test tells when it is fixed.
#[test]
fn a_known_fault_of_libfyaml() {
    assert!(Document::parse("a:\n- \n").is_err());
    assert!(Document::parse("a:\n- \nb: 1\n").is_ok());
    assert!(Document::parse("- \n").is_ok());
}
