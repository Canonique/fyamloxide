// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! The honggfuzz main of the `roundtrip` target.

fn main() {
    loop {
        honggfuzz::fuzz!(|data: &[u8]| {
            fyamloxide_fuzz_targets::roundtrip(data);
        });
    }
}
