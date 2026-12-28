//! The layout of every help page, read from the built binary: each option on
//! one line (STD-01 R22), ten commands flat and more under headings (R41),
//! subcommand pages in stage order (R41), and the root in the flat R42 order.
//!
//! Each check is a function from a page to what is wrong with it, so a test
//! can also show that it finds a fault.
//!
//! What no test can see: each line says by itself what the option does, and its
//! values come after that. The longer truth belongs in `docs/usage.md`.
#![cfg_attr(
    test,
    allow(
        clippy::expect_used,
        clippy::unwrap_used,
        reason = "integration tests assert fixture setup"
    )
)]

mod support;

use support::Fixture;

/// The widest an option's line may be, in columns.
const OPTION_WIDTH: usize = 100;

/// The most commands a page lists flat, and one heading holds (STD-01 R41).
const COMMAND_LIMIT: usize = 10;

/// The program's name as its help writes it.
const TOOL: &str = "Constellation";

/// The root page's commands in the flat STD-01 R42 order for this tool,
/// generated `help` last.
const ROOT_ORDER: &[&str] = &[
    "init",
    "status",
    "completions",
    "hub",
    "node",
    "template",
    "tool",
    "catalog",
    "plugin",
    "mcp",
    "help",
];

/// A heading of a help page and the `(command, summary)` rows under it.
type Section<'a> = (&'a str, Vec<(&'a str, &'a str)>);

/// Every command's path, its visible subcommands without `help`, and its help
/// page as the binary prints it.
fn pages() -> Vec<(String, Vec<String>, String)> {
    let fx = Fixture::new();
    constellation::every_command()
        .into_iter()
        .map(|(path, command)| {
            let subcommands = command
                .get_subcommands()
                .filter(|sub| !sub.is_hide_set() && sub.get_name() != "help")
                .map(|sub| sub.get_name().to_owned())
                .collect();
            let mut args: Vec<&str> = path.split(' ').skip(1).collect();
            args.push("--help");
            let page = support::text(&fx.ok(&args).stdout);
            (path, subcommands, page)
        })
        .collect()
}

/// The page's lists of commands: what stands between the usage line and the
/// options.
fn sections(page: &str) -> Vec<Section<'_>> {
    let mut sections: Vec<Section<'_>> = Vec::new();
    for line in page.lines().skip_while(|line| !line.starts_with("Usage:")) {
        if let Some(row) = line.strip_prefix("  ") {
            if let Some((_, rows)) = sections.last_mut() {
                let (name, summary) = row.split_once("  ").unwrap_or((row, ""));
                rows.push((name, summary.trim()));
            }
        } else if let Some(heading) = line.strip_suffix(':') {
            if heading == "Options" || heading == "Arguments" {
                break;
            }
            sections.push((heading, Vec::new()));
        }
    }
    sections
}

/// Whether `line` declares an option: these are indented, and a sentence below
/// the lists that begins with a flag is not.
fn is_option(line: &str) -> bool {
    line.starts_with("  ") && line.trim_start().starts_with('-')
}

/// What breaks STD-01 R22 on `page`: an option wider than a line, one whose
/// text starts on the next line, and a default or a value given twice.
fn option_faults(page: &str) -> Vec<String> {
    let mut faults = Vec::new();
    for line in page.lines().filter(|line| is_option(line)) {
        let width = line.chars().count();
        if width > OPTION_WIDTH {
            faults.push(format!("{width} columns: {line}"));
        }
        let Some((_, text)) = line.trim_start().split_once("  ") else {
            faults.push(format!("the text is not on the flag's line: {line}"));
            continue;
        };
        if text.matches("[default:").count() > 1 {
            faults.push(format!("two defaults: {line}"));
        }
        let words = text.split("[default:").next().unwrap_or(text);
        let listed = text
            .split_once("[possible values: ")
            .and_then(|(_, rest)| rest.split_once(']'))
            .map_or("", |(values, _)| values);
        for value in listed.split(", ").filter(|value| !value.is_empty()) {
            if words
                .split(|ch: char| !(ch.is_alphanumeric() || ch == '-'))
                .any(|word| word == value)
            {
                faults.push(format!("the value `{value}` twice: {line}"));
            }
        }
    }
    faults
}

/// What breaks STD-01 R41 on `page`, whose command has `subcommands`:
/// more than ten commands stay flat or in one heading (generated `help`
/// does not count), a lone command stands alone under a heading that is
/// not `Integration` or `Plugins`, or a command is not listed once.
fn group_faults(page: &str, subcommands: &[String]) -> Vec<String> {
    let mut faults = Vec::new();
    let sections = sections(page);
    let flat = subcommands.len() <= COMMAND_LIMIT;
    for (heading, rows) in &sections {
        let count = rows.iter().filter(|(name, _)| *name != "help").count();
        if flat != (*heading == "Commands") {
            faults.push(format!(
                "{} commands under `{heading}:`; up to {COMMAND_LIMIT} stay flat, more need groups",
                subcommands.len()
            ));
        }
        if count > COMMAND_LIMIT {
            faults.push(format!("{count} commands under `{heading}:`"));
        }
        if !flat && count == 1 && !matches!(*heading, "Integration" | "Plugins") {
            faults.push(format!("a lone command under `{heading}:`"));
        }
    }
    for name in subcommands {
        let rows = sections.iter().flat_map(|(_, rows)| rows);
        if rows.filter(|(row, _)| row == name).count() != 1 {
            faults.push(format!("`{name}` is not listed once"));
        }
    }
    faults
}

/// A verb's stage and its place within the stage (STD-01 R41): Read is
/// `list`, `show`, then other reads; Create is `add`, `open`, then other
/// creates; Change is `update`, then the noun's own verbs; Finish keeps
/// `close`, `settle`, `retire`, `remove` in that relative order.
fn stage_rank(verb: &str) -> Option<(usize, usize)> {
    let rank = match verb {
        "list" => (0, 0),
        "show" => (0, 1),
        "search" => (0, 2),
        "add" => (1, 0),
        "open" => (1, 1),
        "init" | "install" => (1, 2),
        "update" => (2, 0),
        "fetch" | "upgrade" => (2, 1),
        "close" => (3, 0),
        "settle" => (3, 1),
        "retire" => (3, 2),
        "remove" | "uninstall" => (3, 3),
        _ => return None,
    };
    Some(rank)
}

/// What breaks STD-01 R41's stage order on a subcommand `page`: the verbs
/// out of Read, Create, Change, Finish order, or generated `help` not
/// last on the flat page.
fn stage_faults(page: &str) -> Vec<String> {
    let sections = sections(page);
    let rows: Vec<&str> = sections
        .iter()
        .flat_map(|(_, rows)| rows.iter().map(|(name, _)| *name))
        .collect();
    let mut faults = Vec::new();
    let mut previous: Option<(&str, (usize, usize))> = None;
    for verb in rows.iter().filter(|name| **name != "help") {
        let Some(rank) = stage_rank(verb) else {
            faults.push(format!("`{verb}` belongs to no stage"));
            continue;
        };
        if let Some((before, before_rank)) = previous
            && rank < before_rank
        {
            faults.push(format!("`{verb}` follows `{before}` out of stage order"));
        }
        previous = Some((verb, rank));
    }
    if rows.last() != Some(&"help") {
        faults.push(String::from("generated `help` is not last"));
    }
    faults
}

/// What breaks STD-01 R42 on the root's `page`: the commands are not one
/// flat `Commands` list in this tool's order, generated `help` is not
/// last, or a shared command does not carry its shared words.
fn root_faults(page: &str) -> Vec<String> {
    let mut faults = Vec::new();
    let sections = sections(page);
    let listed: Vec<&str> = sections
        .iter()
        .flat_map(|(_, rows)| rows.iter().map(|(name, _)| *name))
        .collect();
    let expected: Vec<&str> = ROOT_ORDER
        .iter()
        .copied()
        .filter(|name| listed.contains(name))
        .collect();
    let flat = sections.len() == 1
        && sections
            .first()
            .is_some_and(|(heading, _)| *heading == "Commands");
    if !flat || listed != expected {
        faults.push(format!(
            "the root lists {listed:?} under {:?}, not one flat list in R42 order {expected:?}",
            sections.first().map_or("", |(heading, _)| heading)
        ));
    }
    let setup = format!("Set up {TOOL}: ");
    for (name, summary) in sections.iter().flat_map(|(_, rows)| rows) {
        let fits = match *name {
            "init" => summary.len() > setup.len() && summary.starts_with(&setup),
            "completions" => *summary == "Print shell completions",
            "help" => *summary == "Print this message or the help of the given subcommand(s)",
            _ => true,
        };
        if !fits {
            faults.push(format!("`{name}` reads {summary:?}"));
        }
    }
    faults
}

#[test]
fn every_option_is_one_short_line() {
    let mut options = 0;
    for (path, _, page) in pages() {
        options += page.lines().filter(|line| is_option(line)).count();
        assert_eq!(option_faults(&page), Vec::<String>::new(), "`{path}`");
    }
    assert!(options > 0, "the pages must show options");
}

#[test]
fn a_page_stays_flat_up_to_ten_commands_and_is_grouped_above() {
    for (path, subcommands, page) in pages() {
        assert_eq!(
            group_faults(&page, &subcommands),
            Vec::<String>::new(),
            "`{path}`"
        );
    }
}

#[test]
fn the_root_commands_come_in_the_flat_r42_order() {
    let (_, _, root) = pages().into_iter().next().expect("the root page");
    assert_eq!(root_faults(&root), Vec::<String>::new());
}

#[test]
fn subcommand_pages_follow_the_stage_order() {
    for (path, subcommands, page) in pages().into_iter().skip(1) {
        if subcommands.is_empty() {
            continue;
        }
        assert_eq!(stage_faults(&page), Vec::<String>::new(), "`{path}`");
    }
}

#[test]
fn the_option_check_finds_each_fault() {
    let fault = |line: &str| option_faults(line).len();
    assert_eq!(fault("      --size <N>  How many [default: 20]"), 0);
    assert_eq!(fault("--size counts from one."), 0);
    assert_eq!(
        fault("      --level <L>  Weight [default: low] [possible values: low, high]"),
        0
    );
    assert_eq!(fault(&format!("      --size <N>  {}", "x".repeat(83))), 1);
    assert_eq!(fault("      --size <N>\n          How many"), 1);
    assert_eq!(fault("  -s  How many [default: 1] [default: 2]"), 1);
    assert_eq!(
        fault("      --level <L>  low or high [default: low] [possible values: low, high]"),
        2
    );
}

#[test]
fn the_group_check_finds_each_fault() {
    let names = |count: usize| {
        (0..count)
            .map(|index| format!("c{index}"))
            .collect::<Vec<_>>()
    };
    let page = |groups: &[(&str, &[String])]| {
        let mut page = String::from("Usage: x <COMMAND>\n\n");
        for (heading, commands) in groups {
            page.push_str(&format!("{heading}:\n"));
            for command in *commands {
                page.push_str(&format!("  {command}  Do it\n"));
            }
            page.push('\n');
        }
        page + "Options:\n  -h, --help  Print help\n"
    };
    let (eight, ten, eleven) = (names(8), names(10), names(11));
    let clean = |page: &str, commands: &[String]| group_faults(page, commands).is_empty();
    assert!(clean(&page(&[("Commands", &eight)]), &eight));
    assert!(clean(&page(&[("Commands", &ten)]), &ten));
    assert!(!clean(&page(&[("Work", &eight)]), &eight));
    assert!(!clean(&page(&[("Commands", &eleven)]), &eleven));
    assert!(clean(
        &page(&[("Work", &eleven[..6]), ("Change", &eleven[6..])]),
        &eleven
    ));
    assert!(!clean(
        &page(&[("Work", &eleven[..10]), ("Change", &eleven[10..])]),
        &eleven
    ));
    assert!(clean(
        &page(&[("Work", &eleven[..10]), ("Integration", &eleven[10..])]),
        &eleven
    ));
    assert!(!clean(&page(&[("Work", &eleven[1..])]), &eleven));
}

#[test]
fn the_root_check_finds_each_fault() {
    const HELP: &str = "  help  Print this message or the help of the given subcommand(s)\n";
    let clean = |list: &str| root_faults(&format!("Usage: x\n\n{list}")).is_empty();
    assert!(clean(&format!(
        "Commands:\n  init  Set up {TOOL}: its directory\n  status  Show it\n  \
         completions  Print shell completions\n  mcp  Serve it\n{HELP}"
    )));
    assert!(!clean(&format!(
        "Commands:\n  init  Set up {TOOL}: its directory\n  mcp  Serve it\n  \
         status  Show it\n{HELP}"
    )));
    assert!(!clean(&format!(
        "Setup:\n  init  Set up {TOOL}: its directory\n  status  Show it\n{HELP}"
    )));
    assert!(!clean(&format!(
        "Commands:\n  init  Create the directory\n{HELP}"
    )));
    assert!(!clean(&format!(
        "Commands:\n  status  Show it\n{HELP}  mcp  Serve it\n"
    )));
}

#[test]
fn the_stage_check_finds_each_fault() {
    const HELP: &str = "  help  Print this message or the help of the given subcommand(s)\n";
    let page = |verbs: &[&str]| {
        let mut page = String::from("Usage: x <COMMAND>\n\nCommands:\n");
        for verb in verbs {
            page.push_str(&format!("  {verb}  Do it\n"));
        }
        page.push_str(HELP);
        page
    };
    let clean = |verbs: &[&str]| stage_faults(&page(verbs)).is_empty();
    assert!(clean(&[
        "list", "show", "search", "add", "init", "update", "fetch", "remove"
    ]));
    assert!(clean(&["list", "show", "install", "upgrade", "uninstall"]));
    assert!(!clean(&["add", "list", "show"]));
    assert!(!clean(&["show", "list"]));
    assert!(!clean(&["list", "init", "add"]));
    assert!(!clean(&["list", "remove", "update"]));
    assert!(!clean(&["list", "search", "show"]));
    assert!(!stage_faults(&page(&["list"]).replace(HELP, "")).is_empty());
}
