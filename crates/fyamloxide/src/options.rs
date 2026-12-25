// SPDX-FileCopyrightText: 2026 Progmasoft <support@progmasoft.com>
// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! How text is read and written, and the limits against hostile input.

use std::sync::Arc;

use crate::schema::Schema;

/// The deepest nesting that can be allowed: deeper trees are walked with one
/// stack frame per level, and could overflow the stack of a small thread.
pub(crate) const DEPTH_CEILING: usize = 512;

/// The limits that keep hostile input from taking unbounded memory, time or
/// stack. Passing one is an [`Error`](crate::Error) of kind
/// [`Limit`](crate::ErrorKind::Limit).
///
/// ```
/// use fyamloxide::{Limits, ParseOptions};
///
/// let mut limits = Limits::default();
/// limits.max_depth = 8;
/// let deep = "[[[[[[[[[1]]]]]]]]]";
/// assert!(ParseOptions::new().limits(limits).parse(deep).is_err());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// The size of the input in bytes. 64 MiB.
    pub max_input_bytes: usize,
    /// How deep collections may nest, aliases followed. 128; more than 512 is
    /// taken as 512.
    pub max_depth: usize,
    /// How many nodes the input may have. 1 000 000.
    pub max_nodes: usize,
    /// How many documents a stream may have. 100 000.
    pub max_documents: usize,
    /// How many nodes aliases may add to what is written: each alias adds what
    /// it stands for, its own aliases followed. 100 000. This is what stops
    /// the "billion laughs".
    pub max_alias_nodes: usize,
    /// How many bytes of scalar text aliases may add. 16 MiB.
    pub max_alias_bytes: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_input_bytes: 64 << 20,
            max_depth: 128,
            max_nodes: 1_000_000,
            max_documents: 100_000,
            max_alias_nodes: 100_000,
            max_alias_bytes: 16 << 20,
        }
    }
}

impl Limits {
    pub(crate) fn depth(&self) -> usize {
        self.max_depth.min(DEPTH_CEILING)
    }
}

/// How text is read.
///
/// ```
/// use fyamloxide::{ParseOptions, Schema};
///
/// let document = ParseOptions::new()
///     .schema(Schema::Yaml11)
///     .name("settings.yaml")
///     .parse("enabled: yes\n")?;
/// assert_eq!(document.root().get("enabled").map(|node| node.text()), Some(Some("yes")));
/// # Ok::<(), fyamloxide::Error>(())
/// ```
#[derive(Debug, Clone)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent switches, not a state"
)]
pub struct ParseOptions {
    pub(crate) schema: Schema,
    pub(crate) comments: bool,
    pub(crate) duplicate_keys: bool,
    pub(crate) aliases: bool,
    pub(crate) custom_tags: bool,
    pub(crate) merge_keys: bool,
    pub(crate) limits: Limits,
    pub(crate) name: Option<Arc<str>>,
}

impl Default for ParseOptions {
    fn default() -> ParseOptions {
        ParseOptions {
            schema: Schema::Core,
            comments: true,
            duplicate_keys: false,
            aliases: true,
            custom_tags: true,
            merge_keys: false,
            limits: Limits::default(),
            name: None,
        }
    }
}

impl ParseOptions {
    /// The defaults: YAML 1.2 with the core schema, comments kept, duplicate
    /// keys refused, aliases and tags accepted, `<<` an ordinary key.
    #[must_use]
    pub fn new() -> ParseOptions {
        ParseOptions::default()
    }

    /// The types of plain scalars. [`Schema::Yaml11`] also reads the text by
    /// the rules of YAML 1.1 and turns merge keys on.
    #[must_use]
    pub fn schema(mut self, schema: Schema) -> ParseOptions {
        self.schema = schema;
        if schema == Schema::Yaml11 {
            self.merge_keys = true;
        }
        self
    }

    /// Whether comments are kept on the nodes. On by default.
    #[must_use]
    pub fn comments(mut self, keep: bool) -> ParseOptions {
        self.comments = keep;
        self
    }

    /// Whether a mapping may have a key twice. Off by default.
    #[must_use]
    pub fn duplicate_keys(mut self, allow: bool) -> ParseOptions {
        self.duplicate_keys = allow;
        self
    }

    /// Whether aliases (`*name`) may be used. On by default.
    #[must_use]
    pub fn aliases(mut self, allow: bool) -> ParseOptions {
        self.aliases = allow;
        self
    }

    /// Whether tags other than those of the YAML repository (`!!str`, `!!int`,
    /// `!!seq` and so on) may be used. On by default.
    #[must_use]
    pub fn custom_tags(mut self, allow: bool) -> ParseOptions {
        self.custom_tags = allow;
        self
    }

    /// Whether the key `<<` merges the mappings of its value, as YAML 1.1
    /// describes. Off by default.
    #[must_use]
    pub fn merge_keys(mut self, merge: bool) -> ParseOptions {
        self.merge_keys = merge;
        self
    }

    /// The limits on the input.
    #[must_use]
    pub fn limits(mut self, limits: Limits) -> ParseOptions {
        self.limits = limits;
        self
    }

    /// The name of the input, such as its path, which errors then report.
    #[must_use]
    pub fn name(mut self, name: impl Into<Arc<str>>) -> ParseOptions {
        self.name = Some(name.into());
        self
    }
}

/// The form collections are written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum CollectionStyle {
    /// Each as its node says; block when it says nothing.
    #[default]
    Preserve,
    /// All indented.
    Block,
    /// All in `[...]` and `{...}`.
    Flow,
}

/// How YAML is written.
///
/// ```
/// use fyamloxide::{CollectionStyle, Document, EmitOptions};
///
/// let document = Document::parse("a: [1, 2]\n")?;
/// let block = EmitOptions::new().style(CollectionStyle::Block);
/// assert_eq!(document.to_yaml_with(&block)?, "a:\n- 1\n- 2\n");
/// assert_eq!(document.to_yaml()?, "a: [1, 2]\n");
/// # Ok::<(), fyamloxide::Error>(())
/// ```
#[derive(Debug, Clone)]
pub struct EmitOptions {
    pub(crate) style: CollectionStyle,
    pub(crate) indent: u8,
    pub(crate) comments: bool,
    pub(crate) explicit_start: bool,
}

impl Default for EmitOptions {
    fn default() -> EmitOptions {
        EmitOptions {
            style: CollectionStyle::Preserve,
            indent: 2,
            comments: true,
            explicit_start: false,
        }
    }
}

impl EmitOptions {
    /// The defaults: the styles of the nodes, an indent of 2, comments
    /// written. Long lines are not folded: libfyaml's folding changes some
    /// strings.
    #[must_use]
    pub fn new() -> EmitOptions {
        EmitOptions::default()
    }

    /// The form of collections.
    #[must_use]
    pub fn style(mut self, style: CollectionStyle) -> EmitOptions {
        self.style = style;
        self
    }

    /// The spaces of one level of indentation, from 1 to 9.
    #[must_use]
    pub fn indent(mut self, spaces: u8) -> EmitOptions {
        self.indent = spaces.clamp(1, 9);
        self
    }

    /// Whether the comments of the nodes are written. On by default.
    #[must_use]
    pub fn comments(mut self, write: bool) -> EmitOptions {
        self.comments = write;
        self
    }

    /// Whether the first document starts with `---`. Off by default; later
    /// documents of a stream always do.
    #[must_use]
    pub fn explicit_start(mut self, explicit: bool) -> EmitOptions {
        self.explicit_start = explicit;
        self
    }
}
