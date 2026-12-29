//! A test world: a real registry in a temporary home directory, and fakes
//! for every port, with a fake release server behind the `curl` calls.
#![allow(dead_code, reason = "each test file uses its own part of the world")]

use constellation_core::contract::Tool;
use constellation_core::fake::{self, Fakes};
use constellation_core::host::{Host, Machine};
use constellation_core::{Origin, Runtime, Surface};
use constellation_store::Store;
use constellation_system::{Call, Reply};
use cw_base::Clock;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use time::macros::datetime;

/// What the fake release server and the fake programs answer.
#[derive(Debug, Default)]
pub struct Server {
    pub workspaces: Vec<serde_json::Value>,
    pub plugins: Vec<serde_json::Value>,
    /// Files by the last part of their address.
    pub files: BTreeMap<String, Vec<u8>>,
    /// The version `releases/latest` redirects to.
    pub latest: String,
    /// What a binary under `tools/` reports, by its version directory;
    /// absent means it reports that directory's version.
    pub reports: BTreeMap<String, String>,
    /// Addresses that fail, as a download that `curl` cannot finish.
    pub failing: Vec<String>,
    /// Versions under `tools/` whose binary has no `completions` command.
    pub no_completions: Vec<String>,
    /// Programs outside `tools/` and what `--version` prints.
    pub programs: BTreeMap<PathBuf, String>,
}

/// One test's world.
pub struct World {
    pub temp: cw_testkit::TempRoot,
    pub home: PathBuf,
    pub user_home: PathBuf,
    pub path_dir: PathBuf,
    pub fakes: Fakes,
    pub server: Arc<Mutex<Server>>,
    pub runtime: Runtime,
}

impl World {
    pub fn new() -> Self {
        Self::with_machine(|machine| machine)
    }

    pub fn origin() -> Origin {
        Origin::new(Surface::CLI, None)
    }

    pub fn with_machine(adjust: impl FnOnce(Machine) -> Machine) -> Self {
        let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
        let home = temp.path().join("constellation");
        let user_home = temp.path().join("user");
        let path_dir = user_home.join("path-bin");
        let server = Arc::new(Mutex::new(Server {
            latest: String::from("0.60.0"),
            ..Server::default()
        }));
        let answering = Arc::clone(&server);
        let tools = home.join("tools");
        let fakes = Fakes::new(move |call| answer(&mut answering.lock().unwrap(), &tools, call));
        let machine = adjust(Machine::new(
            &home,
            Some(&user_home),
            vec![path_dir.clone()],
        ));
        let host = Host::new(Store::open(&home), machine, fakes.ports());
        let runtime =
            Runtime::new(&home, host).with_clock(Clock::fixed(datetime!(2026-12-12 12:00 UTC)));
        Self {
            temp,
            home,
            user_home,
            path_dir,
            fakes,
            server,
            runtime,
        }
    }

    /// Publish a release of Orbit for this platform: a binary, the
    /// archive, the checksum list and its signature.
    pub fn publish(&self, version: &str) {
        let target = self.runtime.state().machine().target().unwrap();
        let asset = format!("orbit-{target}.tar.gz");
        let binary = format!("orbit {version} binary").into_bytes();
        let archive = fake::archive(&[("orbit", &binary, true), ("NOTICE", b"notice", false)]);
        self.publish_asset(Tool::Orbit, version, &asset, archive);
    }

    /// Publish a signed standalone executable for this platform.
    pub fn publish_binary(&self, tool: Tool, version: &str) {
        let target = self.runtime.state().machine().target().unwrap();
        let binary = format!("{tool} {version} binary").into_bytes();
        self.publish_asset(tool, version, &format!("{tool}-{target}"), binary);
    }

    /// Change one byte of a published file.
    pub fn tamper(&self, version: &str, name: &str) {
        let mut server = self.server.lock().unwrap();
        let file = server.files.get_mut(&format!("v{version}/{name}")).unwrap();
        let last = file.len() - 1;
        file[last] ^= 1;
    }

    /// A program on the fake `PATH` at `path`, reached through `link` when
    /// given, that prints `version_line`.
    pub fn put_program(&self, path: &Path, link: Option<&Path>, version_line: &str) {
        self.fakes.tree.put_file(path, b"#!/bin/sh\n", true);
        if let Some(link) = link {
            self.fakes.tree.put_link(link, path);
        }
        let mut server = self.server.lock().unwrap();
        server
            .programs
            .insert(path.to_path_buf(), version_line.to_owned());
        if let Some(link) = link {
            server
                .programs
                .insert(link.to_path_buf(), version_line.to_owned());
        }
    }

    pub fn calls(&self) -> Vec<Call> {
        self.fakes.runner.calls()
    }

    pub fn downloads(&self) -> usize {
        self.calls()
            .iter()
            .filter(|call| call.program == "curl" && !call.args.iter().any(|arg| arg == "--head"))
            .count()
    }

    /// The registry's tool rows, as text.
    pub fn rows(&self) -> String {
        let snapshot = self.runtime.state().store().read().unwrap();
        format!("{:?}", snapshot.tool_installs().all().unwrap())
    }

    pub fn ready_orbit(&self) {
        self.put_program(&self.path_dir.join("orbit"), None, "orbit 0.60.0");
        self.fakes
            .tree
            .put_file(&self.user_home.join(".orbit/config.toml"), b"", false);
    }

    pub fn normalized(&self, value: impl std::fmt::Debug) -> String {
        format!("{value:?}").replace(self.temp.path().to_str().unwrap(), "<root>")
    }

    fn publish_asset(&self, tool: Tool, version: &str, asset: &str, bytes: Vec<u8>) {
        let list = format!(
            "{}  {asset}\n",
            constellation_store::digest::bytes(&bytes).hex()
        );
        let mut server = self.server.lock().unwrap();
        server.files.insert(format!("v{version}/{asset}"), bytes);
        server.files.insert(
            format!("v{version}/{tool}-checksums.txt"),
            list.clone().into_bytes(),
        );
        server.files.insert(
            format!("v{version}/{tool}-checksums.txt.sig"),
            fake::sign(list.as_bytes()),
        );
    }

    /// Give a second workspace its own repeatable identity.
    pub fn second_identity(&mut self) {
        let mut ports = self.fakes.ports();
        ports.entropy = Arc::new(fake::FixedEntropy([9; 10]));
        let machine = Machine::new(
            &self.home,
            Some(&self.user_home),
            vec![self.path_dir.clone()],
        )
        .with_cwd(Path::new("/work"));
        let host = Host::new(Store::open(&self.home), machine, ports);
        self.runtime = Runtime::new(&self.home, host)
            .with_clock(Clock::fixed(datetime!(2026-12-12 12:00 UTC)));
    }
}

/// The fake release server and programs.
fn answer(server: &mut Server, tools: &Path, call: &Call) -> Result<Reply, cw_base::Error> {
    if call.program == "curl" {
        let url = call.args.last().unwrap().to_string_lossy().into_owned();
        if server
            .failing
            .iter()
            .any(|failing| url.ends_with(failing.as_str()))
        {
            return Ok(Reply {
                code: Some(22),
                stdout: Vec::new(),
                stderr: String::from("curl: (22) The requested URL returned error: 404"),
            });
        }
        if call.args.iter().any(|arg| arg == "--head") {
            let base = url.strip_suffix("/latest").unwrap();
            let tag = format!("{base}/tag/v{}", server.latest);
            return Ok(fake::reply(0, tag));
        }
        let mut parts = url.rsplit('/');
        let name = parts.next().unwrap();
        let tag = parts.next().unwrap();
        return match server.files.get(&format!("{tag}/{name}")) {
            Some(bytes) => Ok(fake::reply(0, bytes.clone())),
            None => Ok(Reply {
                code: Some(22),
                stdout: Vec::new(),
                stderr: String::from("curl: (22) 404"),
            }),
        };
    }
    let program = PathBuf::from(&call.program);
    if let Ok(relative) = program.strip_prefix(tools) {
        // Both staged and published binaries live directly below the version.
        let version = relative
            .parent()
            .and_then(Path::file_name)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let args: Vec<_> = call.args.iter().map(|arg| arg.to_str().unwrap()).collect();
        if let ["completions", shell] = args.as_slice() {
            if server.no_completions.contains(&version) {
                return Ok(Reply {
                    code: Some(2),
                    stdout: Vec::new(),
                    stderr: String::from("error: unrecognized subcommand 'completions'\n"),
                });
            }
            return Ok(fake::reply(
                0,
                format!("# orbit {version} {shell} completions\n"),
            ));
        }
        let reported = server.reports.get(&version).cloned().unwrap_or(version);
        let tool = relative.file_name().unwrap().to_string_lossy();
        return Ok(fake::reply(0, format!("{tool} {reported}\ncommit abc\n")));
    }
    if server.programs.contains_key(&program) && program.ends_with("orbit") {
        let args: Vec<_> = call.args.iter().map(|arg| arg.to_str().unwrap()).collect();
        match args.as_slice() {
            ["workspace", "list", "--json"] => {
                return Ok(fake::reply(
                    0,
                    serde_json::to_vec(&server.workspaces).unwrap(),
                ));
            }
            ["workspace", "init", "--name", name, ..] => {
                server.workspaces.push(
                    serde_json::json!({"name":name,"id":format!("ws_{name}"),"repo_root":call.dir}),
                );
                return Ok(fake::reply(0, ""));
            }
            ["plugin", "list", "--json"] => {
                return Ok(fake::reply(0, serde_json::to_vec(&server.plugins).unwrap()));
            }
            ["plugin", "add", source] => {
                server
                    .plugins
                    .push(serde_json::json!({"name":"notes","version":"1.0.0","source":source}));
                return Ok(fake::reply(0, ""));
            }
            _ => {}
        }
    }
    if let Some(line) = server.programs.get(&program) {
        return Ok(fake::reply(0, format!("{line}\n")));
    }
    Ok(Reply {
        code: None,
        stdout: Vec::new(),
        stderr: format!("no such fake program {}", program.display()),
    })
}
