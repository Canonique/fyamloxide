// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! The libFuzzer main of the `roundtrip` target.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| fyamloxide_fuzz_targets::roundtrip(data));
