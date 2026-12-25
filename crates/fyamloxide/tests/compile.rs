// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! What must not compile. The expected messages are those of one version of
//! the compiler, the one that the `compile` job of CI pins, so the test does
//! not run unless asked for.

#[test]
#[ignore = "the expected output is that of one compiler: run with --run-ignored on it"]
fn what_must_not_compile() {
    trybuild::TestCases::new().compile_fail("tests/ui/*.rs");
}
