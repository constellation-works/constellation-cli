//! Writing a command's output and warnings through the kit's sink.

use constellation_core::app::home::{CompletionScript, Shell};
use constellation_core::{APP, Env, Error};
use cw_cli::{Probe, Sink, Terminal};
use std::fmt::Display;
use std::io::Write;
use std::process::ExitCode;

use super::error::report;
use super::payload::{Output, Payload};
use crate::error;
use crate::output::{catalog, init, plugin, status, template, tool, workspace};

/// Render a command's outcome and return the process exit code: 0, or the
/// code the failure's kind calls for, from the kit (STD-01 R20).
pub(crate) fn finish<O: Write, E: Write>(
    sink: &mut Sink<O, E>,
    outcome: Result<Output, Error>,
) -> ExitCode {
    match outcome.and_then(|output| emit(sink, &output)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => report(sink, &err),
    }
}

/// Warnings and the notice to stderr, then the payload to stdout in the
/// sink's mode, then the flush.
fn emit<O: Write, E: Write>(sink: &mut Sink<O, E>, output: &Output) -> Result<(), Error> {
    let Output {
        payload,
        notice,
        warnings,
    } = output;

    for warning in warnings {
        sink.warn(warning);
    }

    if let Some(notice) = notice {
        sink.notice(notice);
    }

    let json = payload.json();
    let emitted = match payload {
        Payload::Init(init) => sink.emit(&json, |_| init::to_table(init)),
        Payload::Status(status) => sink.emit_text(&json, |_| status::to_text(status)),
        Payload::Tools(tools) => sink.emit(&json, |_| tool::list_table(tools)),
        Payload::Tool(detail) => sink.emit_text(&json, |_| tool::detail_text(detail)),
        Payload::Install(install) => sink.emit_text(&json, |_| tool::install_text(install)),
        Payload::Upgrade(upgrade) => sink.emit(&json, |_| tool::upgrade_table(upgrade)),
        Payload::Uninstall(uninstall) => sink.emit_text(&json, |_| tool::uninstall_text(uninstall)),
        Payload::Catalogs(catalogs) => sink.emit(&json, |_| catalog::list_table(catalogs)),
        Payload::Listed(listed) => sink.emit(&json, |_| catalog::listed_table(listed)),
        Payload::Catalog(detail) => sink.emit_text(&json, |_| catalog::detail_text(detail)),
        Payload::CatalogAdd(add) => sink.emit_text(&json, |_| catalog::add_text(add)),
        Payload::CatalogFetch(fetch) => sink.emit(&json, |_| catalog::fetch_table(fetch)),
        Payload::CatalogRemove(remove) => sink.emit_text(&json, |_| catalog::remove_text(remove)),
        Payload::PluginSearch(search) => sink.emit(&json, |_| plugin::search_table(search)),
        Payload::Plugin(detail) => sink.emit_text(&json, |_| plugin::detail_text(detail)),
        Payload::PluginChange(change) => sink.emit_text(&json, |_| plugin::change_text(change)),
        Payload::PluginUninstall(uninstall) => {
            sink.emit_text(&json, |_| plugin::uninstall_text(uninstall))
        }
        Payload::PluginList(list) => sink.emit_text(&json, |_| plugin::list_text(list)),
        Payload::Setup(setup) => sink.emit_text(&json, |_| workspace::setup_text(setup)),
        Payload::Hubs(hubs) => sink.emit(&json, |_| workspace::hub_table(hubs)),
        Payload::Nodes(nodes) => sink.emit(&json, |_| workspace::node_table(nodes)),
        Payload::Workspace(detail) => sink.emit_text(&json, |_| workspace::detail_text(detail)),
        Payload::Update(update) => sink.emit_text(&json, |_| workspace::update_text(update)),
        Payload::Remove(remove) => sink.emit_text(&json, |_| workspace::remove_text(remove)),
        Payload::Templates(templates) => sink.emit(&json, |_| template::list_table(templates)),
        Payload::Template(detail) => sink.emit_text(&json, |_| template::detail_text(detail)),
        Payload::TemplateRegister(report) => {
            sink.emit_text(&json, |_| template::register_text(report))
        }
        Payload::TemplateRemove(report) => sink.emit_text(&json, |_| template::remove_text(report)),
    };

    emitted
        .and_then(|()| sink.finish())
        .map_err(error::output_error)
}

/// Print the audit log's warning after the command's own output: the line
/// for a command that already ran could not be written. Fail open
/// (STD-02 R31): it never changes the exit code.
pub(crate) fn audit_warning(sink: &mut Sink, warning: &impl Display) {
    sink.warn(&warning.to_string());
}

/// Emit shell completions through `cw_cli::completion::handle`, flush the
/// sink, and return the process exit code.
pub(crate) fn finish_completions<O: Write, E: Write>(
    sink: &mut Sink<O, E>,
    matches: &clap::ArgMatches,
    command: &clap::Command,
) -> ExitCode {
    let mut cleaned = command.clone();
    strip_version_flags(&mut cleaned);
    cw_cli::completion::handle(matches, &cleaned, sink);
    match sink.finish().map_err(error::output_error) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => report(sink, &err),
    }
}

/// Render `constellation`'s own shell completion scripts for `zsh`, `bash` and
/// `fish` using [`cw_cli::completion::handle`].
pub(crate) fn completion_scripts(command: &clap::Command) -> Vec<CompletionScript> {
    let mut cleaned = command.clone();
    strip_version_flags(&mut cleaned);
    Shell::ALL
        .into_iter()
        .filter_map(|shell| {
            let matches = command
                .clone()
                .try_get_matches_from(["constellation", "completions", shell.name()])
                .ok()?;
            let terminal = Terminal::decide(
                &Env::from_vars([] as [(&str, &str); 0]),
                APP,
                Probe::piped(),
                None,
            );
            let mut sink = Sink::new(terminal, Vec::new(), Vec::new());
            if !cw_cli::completion::handle(&matches, &cleaned, &mut sink) {
                return None;
            }
            let _ = sink.finish();
            let (script, _err) = sink.into_parts();
            Some(CompletionScript { shell, script })
        })
        .collect()
}

/// Disable clap's synthetic version flag across `command` and its subcommands
/// before handing it to `cw_cli::completion::handle`. `cw-cli` 0.1.1 builds
/// the command (materializing `ArgAction::Version`) and copies arguments onto a
/// fresh `Command` without `.version(...)`, which trips clap's debug assertion.
fn strip_version_flags(command: &mut clap::Command) {
    *command = std::mem::take(command)
        .disable_version_flag(true)
        .propagate_version(false);
    for sub in command.get_subcommands_mut() {
        strip_version_flags(sub);
    }
}
