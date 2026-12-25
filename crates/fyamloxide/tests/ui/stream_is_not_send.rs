// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

use fyamloxide::ParseOptions;

fn main() {
    let options = ParseOptions::new();
    let mut stream = options.documents("a");
    std::thread::scope(|scope| {
        scope.spawn(move || stream.next().is_some());
    });
}
