<!-- SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co> -->
<!-- SPDX-License-Identifier: MIT -->

# fyamloxide-sys

Raw bindings of [libfyaml](https://github.com/pantoniou/libfyaml), a YAML library in C. Most programs want the safe
crate, [fyamloxide](https://github.com/Canonique/fyamloxide), instead.

The crate builds libfyaml from the source it carries, with libfyaml's own CMake project, and links it statically. It
needs CMake 3.14 or later and a C compiler; it does not need libclang, because the bindings are committed. They cover
libfyaml's core API and its document builder, except the functions that take a `va_list`.

The version's build metadata names the library: `0.1.0+libfyaml.1.0.0-rc2` carries libfyaml 1.0.0-rc2. Where the copy
came from and the SHA-256 of its release archive are in `vendor.txt`; the files are unmodified, and only the parts the
build needs are taken.

The bindings are MIT, as libfyaml is. libfyaml includes code of others under other licenses; see
`THIRD-PARTY-NOTICES.md`.
