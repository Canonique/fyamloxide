// SPDX-FileCopyrightText: 2026 Progmasoft <support@progmasoft.com>
// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! Builds libfyaml from the source in `libfyaml/` with its own `CMake` project,
//! as a static library, and checks that the committed bindings fit the layout
//! the C compiler of this target gives the structs.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=libfyaml");
    println!("cargo:rerun-if-changed=src/layout.c");
    println!("cargo:rerun-if-changed=src/layout_all.c");

    let mut config = cmake::Config::new("libfyaml");
    // Only the library: no tools, no tests, no network, and none of the
    // subsystems that need a compiler extension or libclang.
    config
        .define("BUILD_SHARED_LIBS", "OFF")
        .define("BUILD_TESTING", "OFF")
        .define("ENABLE_NETWORK", "OFF")
        .define("ENABLE_REFLECTION", "OFF")
        .define("ENABLE_GENERIC", "OFF")
        .define("ENABLE_LIBCLANG", "OFF")
        .define("ENABLE_PYTHON_BINDINGS", "OFF")
        .define("ENABLE_PORTABLE_TARGET", "ON")
        // libfyaml looks for libyaml for its tools and tests alone.
        .define("CMAKE_DISABLE_FIND_PACKAGE_yaml", "ON")
        .define("CMAKE_DISABLE_FIND_PACKAGE_PkgConfig", "ON")
        // Optimised in every profile. On MSVC a Debug configuration would
        // also take the debug C runtime, which Rust does not link.
        .profile("Release")
        .build_target("fyaml_static");
    let build_dir = config.build().join("build");

    println!("cargo:rustc-link-search=native={}", build_dir.display());
    // Multi-configuration generators, such as Visual Studio, add a directory.
    println!(
        "cargo:rustc-link-search=native={}",
        build_dir.join("Release").display()
    );
    println!("cargo:rustc-link-lib=static=fyaml_static");
    let family = std::env::var("CARGO_CFG_TARGET_FAMILY").unwrap_or_default();
    let vendor = std::env::var("CARGO_CFG_TARGET_VENDOR").unwrap_or_default();
    if family.contains("unix") && vendor != "apple" {
        println!("cargo:rustc-link-lib=dylib=pthread");
        println!("cargo:rustc-link-lib=dylib=m");
    }

    let mut layout = cc::Build::new();
    layout
        .file("src/layout.c")
        .file("src/layout_all.c")
        .include("libfyaml/include")
        .warnings(false);
    // libfyaml's headers use C11 atomics, which MSVC has only with these: its
    // own project sets the same.
    if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc") {
        layout.flag("/std:c17").flag("/experimental:c11atomics");
    }
    layout.compile("fyamloxide_layout");
}
