//! Reads and writes constellation.toml and the template files; imports contract and error.
//!
//! The files that travel with a workspace or a template: `constellation.toml`
//! ([`Manifest`]), a template's optional `constellation-template.toml`
//! ([`TemplateManifest`]) and the record beside a template snapshot
//! ([`SnapshotRecord`]). Text in, text out: the file tree reads and writes
//! the bytes. An unknown key, a missing field or another schema version is
//! refused, never half-read (STD-01 R29).

use std::fmt::Write as _;
use std::path::Path;

use crate::contract::{
    MANIFEST_SCHEMA, Manifest, ManifestNode, ManifestTemplate, SnapshotRecord, TemplateManifest,
};
use crate::error::Error;

/// The file name of a workspace's identity, at its root.
pub const MANIFEST_FILE: &str = "constellation.toml";

/// The file name of a template's optional manifest, at its root.
pub const TEMPLATE_MANIFEST_FILE: &str = "constellation-template.toml";

/// The most bytes any of these files may hold.
pub const MANIFEST_LIMIT: u64 = 1024 * 1024;

/// The workspace manifest in `text`, read from `path`.
///
/// # Errors
///
/// `manifest_invalid` when `text` is not UTF-8 TOML of the expected shape and
/// schema.
pub fn parse_manifest(path: &Path, text: &[u8]) -> Result<Manifest, cw_base::Error> {
    let invalid = |detail: String| Error::Manifest {
        path: path.to_path_buf(),
        detail,
    };
    let text = std::str::from_utf8(text).map_err(|err| invalid(err.to_string()))?;
    let manifest: Manifest =
        toml::from_str(text).map_err(|err| invalid(err.message().to_owned()))?;
    if manifest.schema != MANIFEST_SCHEMA {
        return Err(invalid(format!(
            "schema {} is not {MANIFEST_SCHEMA}, the one this program reads",
            manifest.schema
        ))
        .into());
    }
    Ok(manifest)
}

/// `manifest` as the text of `constellation.toml`: a fixed order, one
/// table per part, each dependency an inline table.
#[must_use]
pub fn render_manifest(manifest: &Manifest) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "schema = {}", manifest.schema);
    text.push_str("\n[workspace]\n");
    let workspace = &manifest.workspace;
    pair(&mut text, "id", workspace.id.as_str());
    pair(&mut text, "name", workspace.name.as_str());
    if let Some(description) = &workspace.description {
        pair(&mut text, "description", description);
    }
    if let Some(origin) = &manifest.origin {
        text.push_str("\n[origin]\n");
        pair(&mut text, "template", &origin.template);
        pair(&mut text, "digest", &origin.digest.to_string());
    }
    if let Some(hub) = &manifest.hub {
        text.push_str("\n[hub]\n");
        if let Some(division) = &hub.division {
            pair(&mut text, "division", division.as_str());
        }
        if !hub.tools.is_empty() {
            let tools: Vec<&str> = hub.tools.iter().map(|tool| tool.name()).collect();
            list(&mut text, "tools", &tools);
        }
    }
    if !manifest.labels.is_empty() {
        text.push_str("\n[labels]\n");
        for (key, value) in &manifest.labels {
            let _ = writeln!(text, "{} = {}", key_text(key), quote(value));
        }
    }
    for node in &manifest.nodes {
        render_node(&mut text, node);
    }
    for template in &manifest.templates {
        render_template(&mut text, template);
    }
    text
}

/// A template's manifest in `text`, read from `path`.
///
/// # Errors
///
/// `template_manifest_invalid` when `text` is not UTF-8 TOML of the expected
/// shape and schema.
pub fn parse_template_manifest(
    path: &Path,
    text: &[u8],
) -> Result<TemplateManifest, cw_base::Error> {
    let invalid = |detail: String| Error::TemplateManifest {
        path: path.to_path_buf(),
        detail,
    };
    let text = std::str::from_utf8(text).map_err(|err| invalid(err.to_string()))?;
    let manifest: TemplateManifest =
        toml::from_str(text).map_err(|err| invalid(err.message().to_owned()))?;
    if manifest.schema != MANIFEST_SCHEMA {
        return Err(invalid(format!(
            "schema {} is not {MANIFEST_SCHEMA}",
            manifest.schema
        ))
        .into());
    }
    Ok(manifest)
}

/// The record beside a snapshot in `text`, read from `path`.
///
/// # Errors
///
/// `snapshot_record_invalid` when `text` is not a snapshot record.
pub fn parse_snapshot_record(path: &Path, text: &[u8]) -> Result<SnapshotRecord, cw_base::Error> {
    let invalid = |detail: String| Error::SnapshotRecord {
        path: path.to_path_buf(),
        detail,
    };
    let text = std::str::from_utf8(text).map_err(|err| invalid(err.to_string()))?;
    let record: SnapshotRecord =
        toml::from_str(text).map_err(|err| invalid(err.message().to_owned()))?;
    if record.schema != MANIFEST_SCHEMA {
        return Err(invalid(format!("schema {} is not {MANIFEST_SCHEMA}", record.schema)).into());
    }
    Ok(record)
}

/// `record` as the text of the file beside its snapshot.
///
/// # Errors
///
/// `encode_error` when it cannot be written as TOML.
pub fn render_snapshot_record(record: &SnapshotRecord) -> Result<String, cw_base::Error> {
    Ok(toml::to_string(record).map_err(|err| Error::Toml {
        what: "a snapshot record",
        detail: err.to_string(),
    })?)
}

fn render_node(text: &mut String, node: &ManifestNode) {
    text.push_str("\n[[node]]\n");
    pair(text, "id", node.id.as_str());
    pair(text, "name", node.name.as_str());
    for (key, value) in [
        ("path", &node.path),
        ("remote", &node.remote),
        ("branch", &node.branch),
    ] {
        if let Some(value) = value {
            pair(text, key, value);
        }
    }
    let tools: Vec<&str> = node.tools.iter().map(|tool| tool.name()).collect();
    if !tools.is_empty() {
        list(text, "tools", &tools);
    }
    if !node.depends_on.is_empty() {
        let refs: Vec<String> = node
            .depends_on
            .iter()
            .map(|dep| {
                format!(
                    "{{ id = {}, name = {} }}",
                    quote(dep.id.as_str()),
                    quote(dep.name.as_str())
                )
            })
            .collect();
        let _ = writeln!(text, "depends_on = [{}]", refs.join(", "));
    }
}

fn render_template(text: &mut String, template: &ManifestTemplate) {
    text.push_str("\n[[template]]\n");
    pair(text, "name", template.name.as_str());
    pair(text, "kind", template.kind.as_str());
    pair(text, "source", &template.source);
    if let Some(subdir) = &template.subdir {
        pair(text, "subdir", subdir);
    }
    if let Some(revision) = &template.revision {
        pair(text, "revision", revision);
    }
    pair(text, "digest", &template.digest.to_string());
}

fn pair(text: &mut String, key: &str, value: &str) {
    let _ = writeln!(text, "{key} = {}", quote(value));
}

fn list(text: &mut String, key: &str, values: &[&str]) {
    let quoted: Vec<String> = values.iter().map(|value| quote(value)).collect();
    let _ = writeln!(text, "{key} = [{}]", quoted.join(", "));
}

/// A key as TOML writes it: bare when it can be, quoted otherwise.
fn key_text(key: &str) -> String {
    let bare = !key.is_empty()
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
    if bare { key.to_owned() } else { quote(key) }
}

/// `value` as a TOML basic string.
fn quote(value: &str) -> String {
    let mut text = String::with_capacity(value.len() + 2);
    text.push('"');
    for ch in value.chars() {
        match ch {
            '"' => text.push_str("\\\""),
            '\\' => text.push_str("\\\\"),
            '\n' => text.push_str("\\n"),
            '\t' => text.push_str("\\t"),
            '\r' => text.push_str("\\r"),
            ch if ch.is_control() => {
                let _ = write!(text, "\\u{:04X}", u32::from(ch));
            }
            ch => text.push(ch),
        }
    }
    text.push('"');
    text
}
