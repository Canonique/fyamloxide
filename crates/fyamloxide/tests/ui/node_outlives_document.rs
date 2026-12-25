// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

use fyamloxide::Document;

fn main() {
    let node = {
        let document = Document::parse("a: 1").unwrap();
        document.root().get("a").unwrap()
    };
    println!("{node:?}");
}
