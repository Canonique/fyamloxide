// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! The AFL++ main of the `parse` target.

fn main() {
    afl::fuzz!(|data: &[u8]| fyamloxide_fuzz_targets::parse(data));
}
