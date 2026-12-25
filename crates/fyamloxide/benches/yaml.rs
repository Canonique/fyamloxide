// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! Reading and writing small, large and deeply nested documents,
//! through nodes beside `saphyr` and `noyalib` and, with the `serde` feature,
//! through serde beside `noyalib`.

use std::fmt::Write as _;
use std::hint::black_box;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use fyamloxide::Document;
use saphyr::{LoadableYamlNode, Yaml, YamlEmitter};

fn documents() -> [(&'static str, String); 3] {
    let small = "name: api\nports: [80, 443]\ndebug: false\n".to_owned();
    let mut large = String::new();
    for index in 0..2000 {
        let _ = write!(
            large,
            "- id: {index}\n  name: \"item {index}\"\n  tags: [a, b]\n  ratio: 0.5\n"
        );
    }
    let mut deep = String::new();
    for depth in 0..100 {
        let _ = writeln!(deep, "{:depth$}k{depth}:", "");
    }
    [("small", small), ("large", large), ("deep", deep)]
}

fn bench(criterion: &mut Criterion) {
    for (name, text) in documents() {
        let mut group = criterion.benchmark_group(name);
        group.throughput(Throughput::Bytes(text.len() as u64));
        group.bench_function("parse to nodes", |b| {
            b.iter(|| Document::parse(black_box(&text)).unwrap());
        });
        let document = Document::parse(&text).unwrap();
        group.bench_function("write nodes", |b| {
            b.iter(|| black_box(&document).to_yaml().unwrap());
        });
        group.bench_function("parse to nodes, saphyr", |b| {
            b.iter(|| Yaml::load_from_str(black_box(&text)).unwrap());
        });
        let nodes = Yaml::load_from_str(&text).unwrap();
        group.bench_function("write nodes, saphyr", |b| {
            b.iter(|| {
                let mut out = String::new();
                YamlEmitter::new(&mut out)
                    .dump(black_box(&nodes[0]))
                    .unwrap();
                out
            });
        });
        group.bench_function("parse to nodes, noyalib", |b| {
            b.iter(|| noyalib::from_str::<noyalib::Value>(black_box(&text)).unwrap());
        });
        // Its values have no comments and positions; its syntax tree does.
        group.bench_function("parse to syntax tree, noyalib", |b| {
            b.iter(|| noyalib::cst::parse_document(black_box(&text)).unwrap());
        });
        let nodes: noyalib::Value = noyalib::from_str(&text).unwrap();
        group.bench_function("write nodes, noyalib", |b| {
            b.iter(|| noyalib::to_string(black_box(&nodes)).unwrap());
        });
        #[cfg(feature = "serde")]
        {
            group.bench_function("serde to values", |b| {
                b.iter(|| fyamloxide::from_str::<serde_json::Value>(black_box(&text)).unwrap());
            });
            let value: serde_json::Value = fyamloxide::from_str(&text).unwrap();
            group.bench_function("serde from values", |b| {
                b.iter(|| fyamloxide::to_string(black_box(&value)).unwrap());
            });
            group.bench_function("serde to values, noyalib", |b| {
                b.iter(|| noyalib::from_str::<serde_json::Value>(black_box(&text)).unwrap());
            });
            group.bench_function("serde from values, noyalib", |b| {
                b.iter(|| noyalib::to_string(black_box(&value)).unwrap());
            });
        }
        group.finish();
    }
}

criterion_group!(benches, bench);
criterion_main!(benches);
