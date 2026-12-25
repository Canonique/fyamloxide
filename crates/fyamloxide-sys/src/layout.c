/*
 * SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
 * SPDX-License-Identifier: MIT
 */

/*
 * The bindings in bindings.rs are generated once, for x86_64 Linux. This file
 * makes the C compiler of every target confirm what makes that sound: the
 * layout of each struct that Rust reads or writes, written in terms of the
 * pointer size, and enums of the size of int. src/lib.rs asserts the same
 * numbers of the Rust types, so a target that differs fails to build.
 */

#include <stddef.h>
#include <libfyaml.h>

#define CHECK(name, condition) typedef char check_##name[(condition) ? 1 : -1]
#define P sizeof(void *)

CHECK(int_size, sizeof(int) == 4);
CHECK(size_t_size, sizeof(size_t) == P);

CHECK(parse_cfg_size, sizeof(struct fy_parse_cfg) == 4 * P);
CHECK(parse_cfg_flags, offsetof(struct fy_parse_cfg, flags) == P);
CHECK(parse_cfg_diag, offsetof(struct fy_parse_cfg, diag) == 3 * P);

CHECK(builder_cfg_size, sizeof(struct fy_document_builder_cfg) == 6 * P);
CHECK(builder_cfg_diag, offsetof(struct fy_document_builder_cfg, diag) == 5 * P);

CHECK(emitter_cfg_size, sizeof(struct fy_emitter_cfg) == 4 * P);
CHECK(emitter_cfg_output, offsetof(struct fy_emitter_cfg, output) == P);
CHECK(emitter_cfg_diag, offsetof(struct fy_emitter_cfg, diag) == 3 * P);

CHECK(diag_cfg_size, sizeof(struct fy_diag_cfg) == (P == 8 ? 56 : 40));
CHECK(diag_cfg_output, offsetof(struct fy_diag_cfg, output_fn) == P);
CHECK(diag_cfg_level, offsetof(struct fy_diag_cfg, level) == 3 * P);

CHECK(diag_error_msg, offsetof(struct fy_diag_error, msg) == 8 + P);
CHECK(diag_error_line, offsetof(struct fy_diag_error, line) == 8 + 3 * P);
CHECK(diag_error_column, offsetof(struct fy_diag_error, column) == 12 + 3 * P);

CHECK(mark_size, sizeof(struct fy_mark) == P + 8);
CHECK(mark_line, offsetof(struct fy_mark, line) == P);

CHECK(parse_cfg_flags_size, sizeof(enum fy_parse_cfg_flags) == 4);
CHECK(emitter_cfg_flags_size, sizeof(enum fy_emitter_cfg_flags) == 4);
CHECK(node_type_size, sizeof(enum fy_node_type) == 4);
CHECK(node_style_size, sizeof(enum fy_node_style) == 4);
CHECK(event_type_size, sizeof(enum fy_event_type) == 4);
CHECK(comment_placement_size, sizeof(enum fy_comment_placement) == 4);

int fyamloxide_layout_checked(void);
int fyamloxide_layout_checked(void) { return 1; }
