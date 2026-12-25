// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

use fyamloxide::ParseOptions;

fn main() {
    let options = ParseOptions::new();
    let mut stream = {
        let input = String::from("a\n---\nb\n");
        options.documents(&input)
    };
    println!("{:?}", stream.next());
}
