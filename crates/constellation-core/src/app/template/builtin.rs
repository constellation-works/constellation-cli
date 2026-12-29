//! The two templates compiled into the program, from `templates/` at the
//! repository root: `constellation-hub` and `constellation-node`. They have
//! no registry row; their digest is computed from these bytes, so it
//! changes only with a release of the program.

use constellation_store::contract::TemplateKind;

/// Both built-in templates, Hub first.
pub(crate) const ALL: [Builtin; 2] = [HUB, NODE];

/// `constellation-hub`.
const HUB: Builtin = Builtin {
    name: "constellation-hub",
    kind: TemplateKind::Hub,
    items: &[
        Item::Dir("codebases"),
        Item::File(
            ".gitignore",
            include_str!("../../../../../templates/constellation-hub/.gitignore"),
        ),
        Item::File(
            "AGENTS.md",
            include_str!("../../../../../templates/constellation-hub/AGENTS.md"),
        ),
        Item::File(
            "CLAUDE.md",
            include_str!("../../../../../templates/constellation-hub/CLAUDE.md"),
        ),
        Item::File(
            "INDEX.md",
            include_str!("../../../../../templates/constellation-hub/INDEX.md"),
        ),
        Item::File(
            "README.md",
            include_str!("../../../../../templates/constellation-hub/README.md"),
        ),
        Item::File(
            "artifacts/README.md",
            include_str!("../../../../../templates/constellation-hub/artifacts/README.md"),
        ),
        Item::File(
            "constellation-template.toml",
            include_str!("../../../../../templates/constellation-hub/constellation-template.toml"),
        ),
        Item::File(
            "docs/README.md",
            include_str!("../../../../../templates/constellation-hub/docs/README.md"),
        ),
        Item::File(
            "docs/design/README.md",
            include_str!("../../../../../templates/constellation-hub/docs/design/README.md"),
        ),
        Item::File(
            "docs/domain/glossary.md",
            include_str!("../../../../../templates/constellation-hub/docs/domain/glossary.md"),
        ),
        Item::File(
            "docs/runbooks/README.md",
            include_str!("../../../../../templates/constellation-hub/docs/runbooks/README.md"),
        ),
    ],
};

/// `constellation-node`.
const NODE: Builtin = Builtin {
    name: "constellation-node",
    kind: TemplateKind::Node,
    items: &[
        Item::File(
            "AGENTS.md",
            include_str!("../../../../../templates/constellation-node/AGENTS.md"),
        ),
        Item::File(
            "CLAUDE.md",
            include_str!("../../../../../templates/constellation-node/CLAUDE.md"),
        ),
        Item::File(
            "README.md",
            include_str!("../../../../../templates/constellation-node/README.md"),
        ),
        Item::File(
            "constellation-template.toml",
            include_str!("../../../../../templates/constellation-node/constellation-template.toml"),
        ),
        Item::File(
            "docs/README.md",
            include_str!("../../../../../templates/constellation-node/docs/README.md"),
        ),
        Item::File(
            "docs/design/README.md",
            include_str!("../../../../../templates/constellation-node/docs/design/README.md"),
        ),
    ],
};

/// One entry of a built-in template.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Item {
    /// A directory that holds no file of its own.
    Dir(&'static str),
    /// A file: its path and its bytes.
    File(&'static str, &'static str),
}

/// A template compiled into the program.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Builtin {
    /// Its name.
    pub(crate) name: &'static str,
    /// What it makes.
    pub(crate) kind: TemplateKind,
    /// Its entries; parent directories of a file are implied.
    pub(crate) items: &'static [Item],
}
