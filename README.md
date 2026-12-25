<!-- SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co> -->
<!-- SPDX-License-Identifier: MIT -->

# fyamloxide

The name is libfyaml's `fyaml` and "oxide": Rust is iron oxide.

fyamloxide is [libfyaml](https://github.com/pantoniou/libfyaml) for Rust, a general-purpose YAML library by
Canonique. libfyaml reads and writes the text; documents are trees of Rust values that own their data.

| Crate | What it is |
| --- | --- |
| `fyamloxide` | The safe library. |
| `fyamloxide-sys` | libfyaml 1.0.0-rc2 as it was released, built from source, and its raw bindings. |

```rust
use fyamloxide::{Document, EmitOptions, ParseOptions};

fn main() -> fyamloxide::Result<()> {
    let document = Document::parse("# A server.\nhost: localhost  # for now\nports: [80, 443]\n")?;
    let ports = document.root().get("ports");
    assert_eq!(ports.and_then(|ports| ports.get(1)).and_then(|port| port.as_i64()), Some(443));
    assert_eq!(
        document.to_yaml_with(&EmitOptions::new())?,
        "# A server.\nhost: localhost # for now\nports: [80, 443]\n"
    );

    let error = ParseOptions::new().name("server.yaml").parse("a: 1\na: 2\n").unwrap_err();
    assert_eq!(error.to_string(), "server.yaml:2:1: the key `a` is twice, first on line 1");
    Ok(())
}
```

With the `serde` feature:

```rust
fn main() -> fyamloxide::Result<()> {
    let ports: std::collections::BTreeMap<String, u16> = fyamloxide::from_str("http: 80\nhttps: 443\n")?;
    assert_eq!(fyamloxide::to_string(&ports)?, "http: 80\nhttps: 443\n");
    Ok(())
}
```

## Using it

The crates are in Canonique's registry, which `.cargo/config.toml` names:

```toml
[registries.canonique]
index = "sparse+https://rustregistry.canonique.co/index/"
```

```toml
[dependencies]
fyamloxide = { version = "0.1", registry = "canonique" }
```

## What it does

- One document (`Document::parse`) or a stream of them (`parse_all`, and `ParseOptions::documents` one at a time).
- A tree of nodes with their tags, anchors, styles, comments, and line, column and byte offset.
- Building and changing trees, and writing them as YAML or JSON.
- Aliases and, as an option, merge keys (`<<`).
- The core schema of YAML 1.2 (the default), its JSON and failsafe schemas, and the types of YAML 1.1.
- Paths into documents as [JSON Pointers](https://www.rfc-editor.org/rfc/rfc6901).
- Errors with a kind, a message, a position and the name of the file.
- A stricter language by option: no aliases, no tags outside the core schema. Duplicate keys are refused unless
  allowed.

## Limits

Every input is checked against limits, which `ParseOptions::limits` changes:

| Limit | Default |
| --- | --- |
| Bytes of input | 64 MiB |
| Depth of collections | 128 (never more than 512) |
| Nodes of a stream | 1,000,000 |
| Documents of a stream | 100,000 |
| Nodes that aliases add | 100,000 |
| Bytes of text that aliases add | 16 MiB |

Aliases are counted, not expanded: a "billion laughs" document of a few hundred bytes is refused at once, also
through serde.

## What to know

- Long lines are not folded when writing: libfyaml 1.0.0-rc2 changes some strings when it folds.
- An empty plain entry of a sequence is written as `null`, or as `""` if it has a tag, and a collection that is a key
  is written in flow style.
- Comments are written where YAML has room for them, so one can move: after `key:` for the block collection that is
  its value, or above the line when two comments meet on one.
- Faults of libfyaml 1.0.0-rc2 that the library does not hide:
  - A block sequence inside a block mapping that ends with an empty entry, as in `"a:\n- \n"`, is refused when the
    document ends there.
  - A directive other than `%YAML` and `%TAG` is refused; YAML 1.2 asks for a warning.
  - In a tag, a `%XX` escape of a character outside ASCII is refused right after another escape, as in
    `!<x:%C3%A9%C3%A9>`, and at the start of a short local tag, as in `!%C3%A9`. A tag that could only be written so
    is refused when writing.

The [YAML Test Suite](https://github.com/yaml/yaml-test-suite) (release `data-2022-01-17`, 402 cases) passes but for
four cases of unknown directives.

## Features

| Feature | What it adds |
| --- | --- |
| `serde` | `from_str`, `from_slice`, `from_reader`, `from_node`, `Document::deserialize`, `to_string`, `to_writer`, `to_node`, and `Serialize` and `Deserialize` for `Node`. Off by default. |

## Building

`fyamloxide-sys` compiles libfyaml with libfyaml's CMake project, so a build needs CMake 3.14 or later and a C
compiler. It needs no libclang: the bindings are committed, and one set of them is checked against the C compiler of
each target when the crate is built.

The minimum supported Rust version is 1.85 (`rust-version`), which a CI job builds with.

## Platforms

Tested on Linux x86-64 (glibc). The CI workflows also cover Linux arm64, Windows (MSVC) and, in nightly and manual
runs, macOS. Linux with musl and FreeBSD are not covered.

## Compared with

As of 2026-12-25, from crates.io:

- [`fyaml`](https://crates.io/crates/fyaml) 0.5.2 is another safe wrapper of libfyaml (1.0.0-alpha7), with a
  document that stays in libfyaml, path queries, editing that keeps comments, and a serde value type.
  fyamloxide instead reads libfyaml's events into a tree of its own, and has limits on what an input may cost.
- [`serde_yaml`](https://crates.io/crates/serde_yaml), the best-known serde library for YAML, is marked deprecated
  (last release 2024-03); [`serde_yaml_ng`](https://crates.io/crates/serde_yaml_ng) continues it. `from_str` and
  `to_string` here are named as there, and enums are written with `!Variant` tags as `serde_yaml` 0.9 writes them.
- [`saphyr`](https://crates.io/crates/saphyr) and [`yaml-rust2`](https://crates.io/crates/yaml-rust2) are YAML 1.2
  libraries written in Rust, and [`serde-saphyr`](https://crates.io/crates/serde-saphyr) (Rust 1.89) adds serde to
  saphyr's parser.
- [`noyalib`](https://crates.io/crates/noyalib) 0.0.65 (Rust 1.89) is written in Rust without `unsafe`, with serde and a
  syntax tree that keeps comments and layout byte for byte. Its data tree and its serde functions have no comments.

The libraries written in Rust need no C compiler, and they are faster. If that matters more to you than libfyaml,
choose one of them. In microseconds, on an Intel Core i5-3210M (`cargo bench --all-features`, a short run):

| | Small (40 bytes) | Large (2,000 entries) | Deep (100 levels) |
| --- | --- | --- | --- |
| Read, fyamloxide (with comments and positions) | 16 | 19,600 | 221 |
| Read, noyalib, values | 8 | 17,100 | 130 |
| Read, noyalib, syntax tree | 14 | 27,000 | 250 |
| Read, saphyr | 5 | 13,100 | 146 |
| Write, fyamloxide | 13 | 23,100 | 157 |
| Write, noyalib, values | 0.9 | 3,800 | 35 |
| Write, saphyr | 0.8 | 2,100 | 100 |

## License

`fyamloxide` is [MIT](LICENSE.txt). `fyamloxide-sys` is MIT too, and so is the libfyaml in it, which contains code
under the BSD and CC0 licenses; its `license` field names them all. See
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). Patent grants: [PATENTS.md](PATENTS.md).
