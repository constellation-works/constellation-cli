//! The templates repository: rows of the `template` table.
//!
//! This module holds the table's SQL and the mapping between a row and
//! [`Template`]. It returns owned values. The built-in templates have no
//! row.

use cw_sqlite::rusqlite::{Connection, params};
use std::path::Path;

use super::row::{self, Fields};
use crate::contract::{Template, TemplateName};
use crate::error::{BadRecord, Result};

/// Every column, in the order [`into_template`] reads them.
const COLUMNS: &str =
    "name, kind, source, subdir, reference, revision, digest, summary, registered_at";

/// Templates as one read saw them.
#[derive(Clone, Copy, Debug)]
pub struct Templates<'a> {
    conn: Option<&'a Connection>,
    path: &'a Path,
}

impl<'a> Templates<'a> {
    pub(crate) fn new(conn: Option<&'a Connection>, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid template, by name.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the query fails.
    pub fn all(&self) -> std::result::Result<Vec<Template>, cw_base::Error> {
        let Some(conn) = self.conn else {
            return Ok(Vec::new());
        };
        Ok(row::valid(all_rows(conn, self.path)?))
    }

    /// The valid template `name`, if any.
    ///
    /// # Errors
    ///
    /// As [`Templates::all`].
    pub fn get(
        &self,
        name: &TemplateName,
    ) -> std::result::Result<Option<Template>, cw_base::Error> {
        Ok(self
            .all()?
            .into_iter()
            .find(|template| &template.name == name))
    }
}

/// Templates inside one write.
#[derive(Debug)]
pub struct TemplatesMut<'a> {
    conn: &'a Connection,
    path: &'a Path,
}

impl<'a> TemplatesMut<'a> {
    pub(crate) fn new(conn: &'a Connection, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid template as this write sees it.
    ///
    /// # Errors
    ///
    /// As [`Templates::all`].
    pub fn all(&self) -> std::result::Result<Vec<Template>, cw_base::Error> {
        Templates::new(Some(self.conn), self.path).all()
    }

    /// Store `template`, replacing the row of its name.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn put(&mut self, template: &Template) -> std::result::Result<(), cw_base::Error> {
        row::execute(
            self.conn,
            self.path,
            "store a template in",
            "INSERT INTO template (
                name, kind, source, subdir, reference, revision, digest, summary, registered_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (name) DO UPDATE SET
                kind = excluded.kind, source = excluded.source, subdir = excluded.subdir,
                reference = excluded.reference, revision = excluded.revision,
                digest = excluded.digest, summary = excluded.summary,
                registered_at = excluded.registered_at",
            params![
                template.name.as_str(),
                template.kind.as_str(),
                template.source,
                template.subdir,
                template.reference,
                template.revision,
                template.digest.to_string(),
                template.summary,
                row::timestamp(template.registered_at)?,
            ],
        )?;
        Ok(())
    }

    /// Forget the template `name`; `false` when there was none.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn delete(&mut self, name: &TemplateName) -> std::result::Result<bool, cw_base::Error> {
        Ok(row::execute(
            self.conn,
            self.path,
            "forget a template in",
            "DELETE FROM template WHERE name = ?1",
            params![name.as_str()],
        )? > 0)
    }
}

/// The first bad row, for a write's refusal.
pub(crate) fn first_bad(conn: &Connection, path: &Path) -> Result<Option<BadRecord>> {
    Ok(row::bad(all_rows(conn, path)?).into_iter().next())
}

pub(super) fn rejected_records(
    conn: &Connection,
    path: &Path,
) -> Result<Vec<super::RejectedRecord>> {
    Ok(super::rejected("template", all_rows(conn, path)?))
}

fn all_rows(
    conn: &Connection,
    path: &Path,
) -> Result<Vec<std::result::Result<Template, BadRecord>>> {
    let raws = row::select(
        conn,
        path,
        "read the templates in",
        &format!("SELECT {COLUMNS} FROM template ORDER BY name"),
        (),
        9,
    )?;
    Ok(raws
        .into_iter()
        .map(|raw| into_template(Fields::new(raw, path, 0)))
        .collect())
}

fn into_template(mut fields: Fields<'_>) -> std::result::Result<Template, BadRecord> {
    Ok(Template {
        name: fields.parsed(0, "name")?,
        kind: fields.parsed(1, "kind")?,
        source: fields.text(2, "source")?,
        subdir: fields.opt_text(3, "subdir")?,
        reference: fields.opt_text(4, "reference")?,
        revision: fields.opt_text(5, "revision")?,
        digest: fields.parsed(6, "digest")?,
        summary: fields.opt_text(7, "summary")?,
        registered_at: fields.time(8, "registered_at")?,
    })
}
