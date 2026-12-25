// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

use fyamloxide::{Document, Node};

fn main() {
    let mut document = Document::parse("[a]").unwrap();
    let first = document.root().get(0).unwrap();
    document.root_mut().as_sequence_mut().unwrap().push(Node::null());
    println!("{first:?}");
}
