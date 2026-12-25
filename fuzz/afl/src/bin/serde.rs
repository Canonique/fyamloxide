// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! The AFL++ main of the `serde` target.

fn main() {
    afl::fuzz!(|data: &[u8]| fyamloxide_fuzz_targets::serde(data));
}
