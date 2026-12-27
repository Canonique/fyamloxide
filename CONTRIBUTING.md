<!-- SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co> -->
<!-- SPDX-License-Identifier: MIT -->

# Contributing to fyamloxide

## Building and testing

You need Rust 1.85 or later (the tools below may need a newer one), CMake 3.14 or later and a C compiler.

```sh
cargo nextest run --workspace --all-features
cargo test --workspace --doc --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo fmt --all --check
```

The tools are for development only; nothing of them reaches the published packages or raises the library's minimum
Rust version.

## Tests

| What | Where |
| --- | --- |
| Behaviour, hostile input, serde | `crates/fyamloxide/tests/` |
| Properties (proptest); keep its regression files | `tests/properties.rs` |
| Snapshots (insta): messages, output, trees. Review changes with `cargo insta review` | `tests/snapshots.rs` |
| What must not compile (trybuild) | `tests/compile.rs`, `tests/ui/` |
| The YAML Test Suite, with the list of expected differences | `tests/yaml_test_suite.rs`, `testdata/` |

The expected messages of the trybuild test depend on the compiler, so it runs only when asked for, on the toolchain
CI pins: `cargo nextest run -p fyamloxide --run-ignored only -E 'binary(compile)'`. To record new messages, set
`TRYBUILD=overwrite` and read the changes.

## Coverage

```sh
cargo llvm-cov nextest -p fyamloxide --all-features
```

Line coverage of `fyamloxide` is kept at 95 % or more.

## Undefined behaviour and memory errors

Each tool sees a different part:

- **Miri** cannot run C, so it runs the unit tests only: positions, schemas, the tree and its equality, the checks of
  aliases, merge keys and limits, the writer's events, the placing of comments, serde over trees, and the reading of
  C strings from pointers. Nothing that calls libfyaml is under Miri.

  ```sh
  cargo +nightly-2026-11-30 miri test -p fyamloxide --all-features --lib
  ```

- **AddressSanitizer** runs all tests with libfyaml instrumented as well, and finds invalid accesses and leaks:

  ```sh
  CC=clang CFLAGS_x86_64_unknown_linux_gnu="-fsanitize=address -fno-omit-frame-pointer -g" \
  RUSTFLAGS=-Zsanitizer=address cargo +nightly-2026-11-30 nextest run -p fyamloxide -p fyamloxide-sys \
  --all-features --target x86_64-unknown-linux-gnu
  ```

- **Valgrind** (memcheck) also sees reads of uninitialised memory, which AddressSanitizer does not:

  ```sh
  CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER="valgrind --error-exitcode=99 --leak-check=full \
  --errors-for-leak-kinds=definite,indirect --track-origins=yes" PROPTEST_CASES=50 \
  cargo nextest run --profile valgrind -p fyamloxide -p fyamloxide-sys --all-features
  ```

## Threads

The crate has no atomics, no locks and no `unsafe impl Send` or `Sync`, so there is nothing for Loom to test. Which
types are `Send` and `Sync` follows from their fields: `lib.rs` asserts the ones that are, and `tests/ui` that a
stream of documents, which holds a libfyaml parser, cannot go to another thread. libfyaml counts references without
atomics, so no libfyaml object may be shared between threads; parsers and emitters in different threads share no
mutable state that they use.

## Fuzzing

The targets are in `fuzz/targets`, with a main for each of libFuzzer (`fuzz/fuzz_targets`), AFL++ (`fuzz/afl`) and
honggfuzz (`fuzz/honggfuzz`). All three share the seeds in `fuzz/corpus/seeds` and `fuzz/yaml.dict`, and each builds
libfyaml with coverage of its own. `tools/fuzz` builds and runs them:

```sh
tools/fuzz list
tools/fuzz run libfuzzer roundtrip 60 target/fuzz/state/libfuzzer-roundtrip
tools/fuzz mutants target/mutants
```

## Mutation testing

```sh
git diff main > target/change.diff && cargo mutants --in-diff target/change.diff
```

The full run (`tools/fuzz mutants`) is weekly in CI. A surviving mutant gets a test or a note here on why it changes
nothing.

## The vendored libfyaml and the bindings

`crates/fyamloxide-sys/libfyaml` is a part of the release named in `vendor.txt`, unmodified.
`tools/vendor-libfyaml.sh check` compares it with the release archive; `update` takes a new one. Then generate the
bindings again (it needs libclang):

```sh
cargo run --manifest-path tools/bindgen/Cargo.toml
```

CI checks that the committed bindings are current with `-- --check`.

## Writing

Comments and documentation are in plain, precise English (en-US). Every `unsafe` block has a `// SAFETY:` comment that
says why it holds.

## License

By contributing, you confirm that you have the right to submit your contribution, and you agree that it is licensed under
the repository's license, [MIT](LICENSE.txt).
