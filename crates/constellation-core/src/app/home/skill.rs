//! The guide skill, compiled in from `skills/constellation-guide/` at the
//! repository root (STD-11 R2: a test compares each embedded file with its
//! source, byte for byte).

/// The skill's name: its folder's name, and the link's name in a
/// provider's skills folder.
pub const NAME: &str = "constellation-guide";

/// The most bytes one skill file may hold when read back for a comparison.
pub(crate) const FILE_LIMIT: u64 = 64 * 1024;

/// Every file of the skill: its path under the skill's folder, and its
/// bytes.
pub const FILES: &[(&str, &str)] = &[
    (
        "SKILL.md",
        include_str!("../../../../../skills/constellation-guide/SKILL.md"),
    ),
    (
        "references/glossary.md",
        include_str!("../../../../../skills/constellation-guide/references/glossary.md"),
    ),
    (
        "references/setup.md",
        include_str!("../../../../../skills/constellation-guide/references/setup.md"),
    ),
    (
        "references/recovery.md",
        include_str!("../../../../../skills/constellation-guide/references/recovery.md"),
    ),
    (
        "references/recovery-store.md",
        include_str!("../../../../../skills/constellation-guide/references/recovery-store.md"),
    ),
    (
        "references/recovery-tool-installs.md",
        include_str!(
            "../../../../../skills/constellation-guide/references/recovery-tool-installs.md"
        ),
    ),
    (
        "references/recovery-templates.md",
        include_str!("../../../../../skills/constellation-guide/references/recovery-templates.md"),
    ),
];
