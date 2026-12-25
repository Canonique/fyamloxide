#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
# SPDX-License-Identifier: MIT
#
# Checks or replaces the vendored copy of libfyaml.
#
#   tools/vendor-libfyaml.sh check [ARCHIVE]    fail unless the copy matches the release
#   tools/vendor-libfyaml.sh update [ARCHIVE]   replace the copy with the release's files
#
# The version, the address and the SHA-256 of the release archive are in
# crates/fyamloxide-sys/vendor.txt. Without ARCHIVE the script downloads it.
# The files are copied byte for byte; only the parts the build needs are taken.

set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
crate="$root/crates/fyamloxide-sys"
mode=${1:-check}
archive=${2:-}

# What the build of the static library needs. src/tool, src/getopt, src/check
# and src/valgrind are not compiled into it, but CMakeLists.txt names files or
# directories of them when it configures.
paths=(
    LICENSE CMakeLists.txt config.h.in libfyaml.pc.in .tarball-version .libtool-version
    build-aux/git-version-gen cmake include
    src/allocator src/blake3 src/check src/getopt src/lib src/thread src/tool src/util
    src/valgrind src/xxhash
)

field() {
    sed -n "s/^$1 = //p" "$crate/vendor.txt"
}

version=$(field version)
url=$(field url)
sha256=$(field sha256)

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

if [[ -z $archive ]]; then
    archive="$work/libfyaml.tar.gz"
    curl --fail --silent --show-error --location --proto '=https' --tlsv1.2 -o "$archive" "$url"
fi
echo "$sha256  $archive" | sha256sum --check --quiet -

mkdir "$work/release" "$work/expected"
tar -xzf "$archive" -C "$work/release" --strip-components=1
for path in "${paths[@]}"; do
    mkdir -p "$work/expected/$(dirname "$path")"
    cp -R "$work/release/$path" "$work/expected/$path"
done
# Autotools files are not part of the CMake build.
find "$work/expected" -name 'Makefile.am' -delete
find "$work/expected" -name 'Makefile.in' -delete

case $mode in
    check)
        diff -r "$work/expected" "$crate/libfyaml"
        echo "crates/fyamloxide-sys/libfyaml matches libfyaml $version"
        ;;
    update)
        rm -rf "$crate/libfyaml"
        cp -R "$work/expected" "$crate/libfyaml"
        echo "crates/fyamloxide-sys/libfyaml is now libfyaml $version; see CONTRIBUTING.md"
        ;;
    *)
        echo "usage: $0 check|update [ARCHIVE]" >&2
        exit 2
        ;;
esac
