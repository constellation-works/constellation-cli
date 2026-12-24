//! The layout of every help page, read from the built binary: each option on
//! one line (STD-01 R22), long command lists under headings (R41), and the
//! shared setup commands first (R42).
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

/// The most commands a page lists flat, and one heading holds.
const COMMAND_LIMIT: usize = 7;

/// The program's name as its help writes it.
const TOOL: &str = "Constellation";

/// The program's own setup commands, listed between `config` and
/// `completions`.
const OWN_SETUP: &[&str] = &["status"];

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

/// What breaks STD-01 R41 on `page`, whose command has `subcommands`.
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
        if count > COMMAND_LIMIT && *heading != "Setup" {
            faults.push(format!("{count} commands under `{heading}:`"));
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

/// What breaks STD-01 R42 on the root's `page`, where `own` are the program's
/// own setup commands.
fn setup_faults(page: &str, own: &[&str]) -> Vec<String> {
    let mut faults = Vec::new();
    let sections = sections(page);
    let listed: Vec<&str> = sections
        .iter()
        .flat_map(|(_, rows)| rows.iter().map(|(name, _)| *name))
        .collect();
    let expected: Vec<&str> = ["init", "update", "config"]
        .iter()
        .chain(own)
        .chain(&["completions", "help"])
        .copied()
        .filter(|name| listed.contains(name))
        .collect();
    let Some((heading, rows)) = sections.first() else {
        return vec![String::from("the page lists no command")];
    };
    let first: Vec<&str> = rows.iter().map(|(name, _)| *name).collect();
    let in_order = match *heading {
        "Commands" => first.starts_with(&expected),
        "Setup" => first == expected,
        _ => false,
    };
    if !in_order {
        faults.push(format!(
            "`{heading}:` begins with {first:?}, not with {expected:?}"
        ));
    }
    let setup = format!("Set up {TOOL}: ");
    for (name, summary) in sections.iter().flat_map(|(_, rows)| rows) {
        let fits = match *name {
            "init" => summary.len() > setup.len() && summary.starts_with(&setup),
            "update" => {
                *summary == format!("Install a {TOOL} release and bring its files up to date")
            }
            "config" => *summary == format!("Show or update {TOOL} configuration"),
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
fn a_page_stays_flat_up_to_seven_commands_and_is_grouped_above() {
    for (path, subcommands, page) in pages() {
        assert_eq!(
            group_faults(&page, &subcommands),
            Vec::<String>::new(),
            "`{path}`"
        );
    }
}

#[test]
fn the_setup_commands_come_first_with_their_shared_words() {
    let (_, _, root) = pages().into_iter().next().expect("the root page");
    assert_eq!(setup_faults(&root, OWN_SETUP), Vec::<String>::new());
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
    let (seven, eight, nine) = (names(7), names(8), names(9));
    let clean = |page: &str, commands: &[String]| group_faults(page, commands).is_empty();
    assert!(clean(&page(&[("Commands", &seven)]), &seven));
    assert!(!clean(&page(&[("Work", &seven)]), &seven));
    assert!(!clean(&page(&[("Commands", &eight)]), &eight));
    assert!(clean(
        &page(&[("Setup", &eight[..1]), ("Work", &eight[1..])]),
        &eight
    ));
    assert!(clean(
        &page(&[("Setup", &nine[..8]), ("Work", &nine[8..])]),
        &nine
    ));
    assert!(!clean(
        &page(&[("Work", &nine[..8]), ("Setup", &nine[8..])]),
        &nine
    ));
    assert!(!clean(&page(&[("Work", &eight[1..])]), &eight));
}

#[test]
fn the_setup_check_finds_each_fault() {
    const HELP: &str = "  help  Print this message or the help of the given subcommand(s)\n";
    let clean = |list: &str| setup_faults(&format!("Usage: x\n\n{list}"), &["status"]).is_empty();
    assert!(clean(&format!(
        "Setup:\n  init  Set up {TOOL}: its directory\n  status  Show it\n  \
         completions  Print shell completions\n{HELP}\nWork:\n  item  Add items\n"
    )));
    assert!(clean(&format!(
        "Commands:\n  status  Show it\n{HELP}  item  Add items\n"
    )));
    assert!(!clean(&format!(
        "Commands:\n  item  Add items\n  status  Show it\n{HELP}"
    )));
    assert!(!clean(&format!(
        "Work:\n  item  Add items\n\nSetup:\n  status  Show it\n{HELP}"
    )));
    assert!(!clean(&format!(
        "Commands:\n  init  Create the directory\n{HELP}"
    )));
}
