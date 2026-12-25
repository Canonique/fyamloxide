// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

use fyamloxide::Node;

fn main() {
    let text = {
        let node = Node::string("x");
        node.text().unwrap()
    };
    println!("{text}");
}
