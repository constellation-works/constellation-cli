//! The `template` payloads and their human views: the list as a table, one
//! template and each write's report as lined-up text.

use constellation_core::app::template::{
    RegisterReport, RemoveReport, TemplateDetail, TemplateFile, TemplateInfo,
};
use cw_cli::{Cell, Column, Role, Table};
use serde::Serialize;

use crate::output::text::{aligned, or_dash, timestamp};

/// One template as a list row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct TemplateRowPayload {
    /// Its name.
    pub(crate) name: String,
    /// `hub` or `node`.
    pub(crate) kind: &'static str,
    /// `built-in` or `registered`.
    pub(crate) origin: &'static str,
    /// Where it was read from; `null` for a built-in one.
    pub(crate) source: Option<String>,
    /// The directory inside the source.
    pub(crate) subdir: Option<String>,
    /// The reference a Git source was resolved from.
    pub(crate) reference: Option<String>,
    /// The commit a Git source was pinned to.
    pub(crate) revision: Option<String>,
    /// The snapshot's digest.
    pub(crate) digest: String,
    /// What it is for.
    pub(crate) summary: Option<String>,
    /// When it was registered, RFC 3339.
    pub(crate) registered_at: Option<String>,
    /// For a directory source: whether it no longer has the snapshot's
    /// digest.
    pub(crate) source_changed: Option<bool>,
}

impl TemplateRowPayload {
    /// The source as the views word it.
    fn source_text(&self) -> String {
        let Some(source) = &self.source else {
            return String::from("this program");
        };
        let mut text = source.clone();
        if let Some(subdir) = &self.subdir {
            text.push_str(&format!(" ({subdir})"));
        }
        if let Some(revision) = &self.revision {
            text.push_str(&format!(
                " @ {}",
                revision.chars().take(12).collect::<String>()
            ));
        }
        if self.source_changed == Some(true) {
            text.push_str(" (source has changed)");
        }
        text
    }
}

impl From<&TemplateInfo> for TemplateRowPayload {
    fn from(info: &TemplateInfo) -> Self {
        Self {
            name: info.name.clone(),
            kind: info.kind.as_str(),
            origin: info.origin.as_str(),
            source: info.source.clone(),
            subdir: info.subdir.clone(),
            reference: info.reference.clone(),
            revision: info.revision.clone(),
            digest: info.digest.to_string(),
            summary: info.summary.clone(),
            registered_at: info.registered_at.map(timestamp),
            source_changed: info.source_changed,
        }
    }
}

/// One file of a template.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct TemplateFilePayload {
    /// Its path.
    pub(crate) path: String,
    /// Whether it is executable.
    pub(crate) executable: bool,
    /// A link's target.
    pub(crate) link: Option<String>,
    /// Whether it is a CI workflow.
    pub(crate) ci_workflow: bool,
    /// Whether it is an agent instruction file.
    pub(crate) agent_instructions: bool,
}

impl From<&TemplateFile> for TemplateFilePayload {
    fn from(file: &TemplateFile) -> Self {
        Self {
            path: file.path.clone(),
            executable: file.executable,
            link: file.link.clone(),
            ci_workflow: file.ci_workflow,
            agent_instructions: file.agent_instructions,
        }
    }
}

/// One template in detail.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct TemplateDetailPayload {
    /// The list row's fields.
    #[serde(flatten)]
    pub(crate) row: TemplateRowPayload,
    /// The snapshot.
    pub(crate) snapshot: Option<String>,
    /// Whether the snapshot still has its digest.
    pub(crate) verified: bool,
    /// How many files it holds.
    pub(crate) file_count: usize,
    /// How many are executable.
    pub(crate) executables: usize,
    /// How many are CI workflows.
    pub(crate) ci_workflows: usize,
    /// How many are agent instruction files.
    pub(crate) agent_files: usize,
    /// The files whose placeholders are filled.
    pub(crate) substitute: Vec<String>,
    /// The commands printed after `init`.
    pub(crate) next: Vec<String>,
    /// Every file, with `--files`.
    pub(crate) files: Option<Vec<TemplateFilePayload>>,
}

impl From<&TemplateDetail> for TemplateDetailPayload {
    fn from(detail: &TemplateDetail) -> Self {
        let mut row = TemplateRowPayload::from(&detail.info);
        if detail.source_changed.is_some() {
            row.source_changed = detail.source_changed;
        }
        Self {
            row,
            snapshot: detail
                .snapshot
                .as_ref()
                .map(|path| path.display().to_string()),
            verified: detail.verified,
            file_count: detail.file_count,
            executables: detail.executables,
            ci_workflows: detail.ci_workflows,
            agent_files: detail.agent_files,
            substitute: detail.substitutes.clone(),
            next: detail.next.clone(),
            files: detail
                .files
                .as_ref()
                .map(|files| files.iter().map(TemplateFilePayload::from).collect()),
        }
    }
}

/// What `template register` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct TemplateRegisterPayload {
    /// The name.
    pub(crate) name: String,
    /// `hub` or `node`.
    pub(crate) kind: &'static str,
    /// The source.
    pub(crate) source: String,
    /// The directory inside the source.
    pub(crate) subdir: Option<String>,
    /// The reference a Git source was resolved from.
    pub(crate) reference: Option<String>,
    /// The commit it was pinned to.
    pub(crate) revision: Option<String>,
    /// The snapshot's digest.
    pub(crate) digest: String,
    /// Where the snapshot is.
    pub(crate) snapshot: String,
    /// `registered`, `refreshed`, `unchanged`, `would register` or
    /// `would refresh`.
    pub(crate) result: &'static str,
    /// Whether the source has moved on from the snapshot.
    pub(crate) source_changed: Option<bool>,
    /// The quoted command that takes a source that has moved on; text only.
    #[serde(skip)]
    pub(crate) refresh_command: Option<String>,
    /// The top-level directories left out: `.git` and `.orbit`.
    pub(crate) excluded: Vec<String>,
}

impl TemplateRegisterPayload {
    /// The stderr line naming what was written (STD-01 R30).
    pub(crate) fn notice(&self) -> Option<String> {
        match self.result {
            "registered" | "refreshed" => Some(format!(
                "{} template {} as {}, stored read-only at {}",
                self.result, self.name, self.digest, self.snapshot
            )),
            "would register" | "would refresh" => {
                Some(String::from("dry run: nothing was changed"))
            }
            _ => None,
        }
    }
}

impl From<&RegisterReport> for TemplateRegisterPayload {
    fn from(report: &RegisterReport) -> Self {
        Self {
            name: report.name.to_string(),
            kind: report.kind.as_str(),
            source: report.source.clone(),
            subdir: report.subdir.clone(),
            reference: report.reference.clone(),
            revision: report.revision.clone(),
            digest: report.digest.to_string(),
            snapshot: report.snapshot.display().to_string(),
            result: report.result.as_str(),
            source_changed: report.source_changed,
            refresh_command: report.refresh_command.clone(),
            excluded: report.excluded.clone(),
        }
    }
}

/// What `template remove` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct TemplateRemovePayload {
    /// The name.
    pub(crate) name: String,
    /// The snapshot's digest.
    pub(crate) digest: String,
    /// Whether the snapshot was, or would be, deleted.
    pub(crate) snapshot_removed: bool,
    /// Whether this was a dry run.
    pub(crate) dry_run: bool,
}

impl TemplateRemovePayload {
    /// The stderr line naming what was written (STD-01 R30).
    pub(crate) fn notice(&self) -> Option<String> {
        Some(if self.dry_run {
            String::from("dry run: nothing was changed")
        } else {
            format!(
                "forgot template {}; workspaces made from it are untouched",
                self.name
            )
        })
    }
}

impl From<&RemoveReport> for TemplateRemovePayload {
    fn from(report: &RemoveReport) -> Self {
        Self {
            name: report.name.to_string(),
            digest: report.digest.to_string(),
            snapshot_removed: report.snapshot_removed,
            dry_run: report.dry_run,
        }
    }
}

/// The first characters of a digest's hex, for a table.
fn short(digest: &str) -> String {
    digest
        .strip_prefix("sha256:")
        .unwrap_or(digest)
        .chars()
        .take(8)
        .collect()
}

/// `template list` as a table.
pub(super) fn list_table(templates: &[TemplateRowPayload]) -> Table {
    let mut table = Table::new([
        Column::new("TEMPLATE"),
        Column::new("KIND"),
        Column::new("ORIGIN"),
        Column::new("SOURCE"),
        Column::new("DIGEST"),
        Column::new("SUMMARY"),
    ]);
    for template in templates {
        table = table.row([
            Cell::new(&template.name),
            Cell::new(template.kind),
            Cell::new(template.origin).role(if template.origin == "built-in" {
                Role::Muted
            } else {
                Role::Active
            }),
            Cell::new(template.source_text()),
            Cell::new(short(&template.digest)),
            match &template.summary {
                Some(summary) => Cell::new(summary),
                None => Cell::new("-").role(Role::Muted),
            },
        ]);
    }
    table
}

/// One template, a field per line.
pub(super) fn detail_text(detail: &TemplateDetailPayload) -> String {
    let row = &detail.row;
    let field = |name: &str, value: String| vec![name.to_owned(), value];
    let origin = match &row.registered_at {
        Some(at) => format!("{} {}", row.origin, at.get(..10).unwrap_or(at)),
        None => row.origin.to_owned(),
    };
    let mut rows = vec![
        field("TEMPLATE", row.name.clone()),
        field("KIND", row.kind.to_owned()),
        field("ORIGIN", origin),
        field("SOURCE", row.source_text()),
    ];
    if let Some(revision) = &row.revision {
        let mut text = revision.clone();
        if let Some(reference) = &row.reference {
            text.push_str(&format!(" ({reference} when registered)"));
        }
        rows.push(field("REVISION", text));
    }
    rows.push(field(
        "DIGEST",
        format!(
            "{}, {}",
            row.digest,
            if detail.verified {
                "snapshot verified"
            } else {
                "SNAPSHOT DOES NOT MATCH"
            }
        ),
    ));
    if let Some(snapshot) = &detail.snapshot {
        rows.push(field("SNAPSHOT", snapshot.clone()));
    }
    rows.push(field("SUMMARY", or_dash(row.summary.as_deref())));
    rows.push(field(
        "FILES",
        format!(
            "{}, of which {} executable, {} CI workflows, {} agent instruction files",
            detail.file_count, detail.executables, detail.ci_workflows, detail.agent_files
        ),
    ));
    rows.push(field(
        "SUBSTITUTES",
        if detail.substitute.is_empty() {
            String::from("-")
        } else {
            detail.substitute.join(", ")
        },
    ));
    for (index, command) in detail.next.iter().enumerate() {
        rows.push(field(if index == 0 { "NEXT" } else { "" }, command.clone()));
    }
    let mut text = aligned(&rows);
    if let Some(files) = &detail.files {
        text.push('\n');
        let mut lines = vec![["PATH", "MARKS"].map(String::from).to_vec()];
        for file in files {
            let mut marks = Vec::new();
            if file.executable {
                marks.push(String::from("executable"));
            }
            if file.ci_workflow {
                marks.push(String::from("CI workflow"));
            }
            if file.agent_instructions {
                marks.push(String::from("agent instructions"));
            }
            if let Some(link) = &file.link {
                marks.push(format!("link to {link}"));
            }
            lines.push(vec![
                file.path.clone(),
                if marks.is_empty() {
                    String::from("-")
                } else {
                    marks.join(", ")
                },
            ]);
        }
        text.push_str(&aligned(&lines));
    }
    text
}

/// `template register`'s report.
pub(super) fn register_text(report: &TemplateRegisterPayload) -> String {
    let mut rows = Vec::new();
    if let Some(revision) = &report.revision {
        rows.push(vec![
            String::from("RESOLVED"),
            format!(
                "{} to {revision}",
                report.reference.as_deref().unwrap_or("the default branch")
            ),
        ]);
    }
    rows.push(vec![
        report.result.to_uppercase(),
        format!("{} ({})  {}", report.name, report.kind, report.digest),
    ]);
    rows.push(vec![
        String::from("STORED"),
        format!("{}   read-only", report.snapshot),
    ]);
    if !report.excluded.is_empty() {
        rows.push(vec![String::from("LEFT OUT"), report.excluded.join(", ")]);
    }
    if report.source_changed == Some(true)
        && report.result == "unchanged"
        && let Some(command) = &report.refresh_command
    {
        rows.push(vec![
            String::from("SOURCE"),
            format!("has changed since the snapshot; run `{command}` to take it"),
        ]);
    }
    aligned(&rows)
}

/// `template remove`'s report.
pub(super) fn remove_text(report: &TemplateRemovePayload) -> String {
    let verb = if report.dry_run {
        "WOULD REMOVE"
    } else {
        "REMOVED"
    };
    let snapshot = if report.snapshot_removed {
        "and its snapshot"
    } else {
        "; its snapshot stays, another name points at it"
    };
    aligned(&[vec![
        verb.to_owned(),
        format!("{} {} {snapshot}", report.name, report.digest),
    ]])
}
