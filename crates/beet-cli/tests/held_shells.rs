//! A person's shells over runtimes started, killed and started again, each
//! the `beet` this package builds: held by a process of their own, they
//! outlive every one of them.
#![cfg(target_os = "linux")]
beet::test_main!();

use beet::prelude::*;
use futures_lite::AsyncReadExt;
use std::io::BufRead;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;

/// A person logged in to a machine, with two packages declaring a shell: one
/// answers its routes and one shows it in a terminal.
struct Person {
	/// Holds the packages, and what they left running.
	home: TempDir,
}

impl Person {
	fn new() -> Self {
		let person = Self {
			home: TempDir::new().unwrap(),
		};
		for folder in ["state", "serving", "showing"] {
			std::fs::create_dir(person.path(folder)).unwrap();
		}
		person.declare("");
		person
	}

	/// Declares the shell of each package with `attributes`.
	fn declare(&self, attributes: &str) {
		let bash = TestShell::attributes();
		for (package, server) in
			[("serving", "CliServer"), ("showing", "TuiServer")]
		{
			std::fs::write(
				self.path(package).join("main.bsx"),
				format!(
					r#"<CallOnReady {{{server}}}>
<Router>
	<Route path="shell"><Shell {attributes} {bash}/></Route>
	<Route path="terminal/:key" {{ScenePage{{document:"Terminal.bsx"}}}}/>
</Router>
</CallOnReady>"#
				),
			)
			.unwrap();
			for (name, document) in [
				(
					"Terminal.bsx",
					r#"<Instance document="TerminalOf.bsx" {RequestProps}/>"#,
				),
				(
					"TerminalOf.bsx",
					r#"<StringField name="key"/>
<PtyView aria-label="a shell" bx:token:height=ViewportHeight(100) {View{subject:$prop:key}}>No such shell</PtyView>"#,
				),
			] {
				std::fs::write(self.path(package).join(name), document)
					.unwrap();
			}
		}
	}

	fn path(&self, path: &str) -> PathBuf {
		PathBuf::from(self.home.path().join(path).as_str())
	}

	fn socket(&self) -> PathBuf { self.path("state/beet/holder.sock") }

	/// A runtime of `package`'s given `args`.
	fn beet(&self, package: &str, args: &[&str]) -> Command {
		let mut beet = Command::new(env!("CARGO_BIN_EXE_beet"));
		beet.args(args)
			.current_dir(self.path(package))
			.env("HOME", self.path(""))
			.env("XDG_STATE_HOME", self.path("state"))
			.stdin(Stdio::null())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped());
		beet
	}

	/// What a runtime started for the route at `args` alone answers, or what
	/// it says is wrong.
	fn ask(&self, args: &[&str]) -> Result<String, String> {
		let output = self.beet("serving", args).output().unwrap();
		match output.status.success() {
			true => Ok(String::from_utf8(output.stdout).unwrap()),
			false => Err(String::from_utf8_lossy(&output.stderr).to_string()),
		}
	}

	fn open(&self) -> PtySessionInfo {
		json_ext::from_str(&self.ask(&["shell/open"]).unwrap()).unwrap()
	}

	fn list(&self) -> Vec<PtySessionInfo> {
		json_ext::from_str(&self.ask(&["shell/list"]).unwrap()).unwrap()
	}

	fn write(&self, key: Tid, text: &str) {
		self.ask(&[&format!("shell/write/{key}"), &format!("--body={text}")])
			.unwrap();
	}

	/// A runtime started to read the shell at `key` from `cursor` on.
	fn read(&self, key: Tid, cursor: u64) -> Reading {
		let mut runtime = self
			.beet("serving", &[
				&format!("shell/read/{key}"),
				&format!("--cursor={cursor}"),
			])
			.stderr(Stdio::null())
			.spawn()
			.unwrap();
		Reading {
			lines: std::io::BufReader::new(runtime.stdout.take().unwrap()),
			runtime,
			entries: default(),
		}
	}
}

impl Person {
	/// Waits for the page of the shell at `key`, in a runtime started in a
	/// terminal, to show `text`, then kills that runtime.
	fn shows(&self, key: Tid, text: &str) {
		let runtime = ChildProcess::new(env!("CARGO_BIN_EXE_beet"))
			.with_args([format!("terminal/{key}")])
			.with_cwd(AbsPath::new(self.path("showing")).unwrap())
			.with_env("HOME", self.path("").to_string_lossy())
			.with_env("XDG_STATE_HOME", self.path("state").to_string_lossy())
			.with_env("TERM", "xterm-256color")
			.spawn_pty(PtySize::default())
			.unwrap();
		let mut reader = runtime.reader();
		let mut drawn = Vec::new();
		async_ext::block_on(async {
			let mut buffer = [0; 4096];
			while !String::from_utf8_lossy(&drawn).contains(text) {
				match reader.read(&mut buffer).await {
					Ok(read) if read > 0 => {
						drawn.extend_from_slice(&buffer[..read])
					}
					_ => panic!(
						"never drew {text:?}: {}",
						String::from_utf8_lossy(&drawn)
					),
				}
			}
		});
		drop(runtime);
	}
}

/// A shell a test leaves running is no other's to find.
impl Drop for Person {
	fn drop(&mut self) {
		if self.socket().exists() {
			self.ask(&["shell/end-all"]).ok();
		}
	}
}

/// A runtime reading a shell.
struct Reading {
	runtime: Child,
	lines: std::io::BufReader<std::process::ChildStdout>,
	/// Every entry it answered.
	entries: Vec<PtyEntry>,
}

impl Reading {
	/// The next entry, `None` at the end.
	fn next(&mut self) -> Option<PtyEntry> {
		let mut line = String::new();
		if self.lines.read_line(&mut line).unwrap() == 0 {
			return None;
		}
		match PtyRead::parse_line(&line).unwrap() {
			PtyRead::Entry(entry) => {
				self.entries.push(entry.clone());
				Some(entry)
			}
			other => panic!("no entry: {other:?}"),
		}
	}

	/// Reads until what was printed holds `text`.
	fn until(&mut self, text: &str) {
		while !printed(&self.entries).contains(text) {
			if self.next().is_none() {
				panic!("ended before {text:?}: {}", printed(&self.entries));
			}
		}
	}

	/// The runtime is gone as a crash takes it, answering what it had read.
	fn kill(mut self) -> Vec<PtyEntry> {
		self.runtime.kill().unwrap();
		self.runtime.wait().unwrap();
		core::mem::take(&mut self.entries)
	}
}

impl Drop for Reading {
	fn drop(&mut self) {
		self.runtime.kill().ok();
		self.runtime.wait().ok();
	}
}

/// What `entries` printed.
fn printed(entries: &[PtyEntry]) -> String {
	entries
		.iter()
		.filter_map(|entry| match &entry.event {
			PtyEvent::Output(bytes) => {
				Some(String::from_utf8_lossy(bytes).to_string())
			}
			_ => None,
		})
		.collect()
}

/// The process that started `pid`.
fn parent(pid: u32) -> u32 {
	fs_ext::read_to_string(format!("/proc/{pid}/stat"))
		.unwrap()
		.rsplit_once(") ")
		.unwrap()
		.1
		.split(' ')
		.nth(1)
		.unwrap()
		.parse()
		.unwrap()
}

/// Waits for `is_met`.
fn until(what: &str, mut is_met: impl FnMut() -> bool) {
	let deadline = Instant::now() + Duration::from_secs(10);
	while !is_met() {
		if Instant::now() > deadline {
			panic!("never {what}");
		}
		std::thread::sleep(Duration::from_millis(10));
	}
}

/// A shell and its jobs run on with the runtimes reading and showing it
/// killed, and those started after go on from where they were, every line once
/// and in order. The last shell's end leaves no job, no holder and no socket.
#[beet::test(timeout_ms = 60_000)]
fn outlives_its_runtime() {
	let person = Person::new();
	let shell = person.open();
	let pid = shell.pid.unwrap();
	let holder = parent(pid);

	// it listens to nobody else
	let mode = |path: PathBuf| {
		std::fs::metadata(path).unwrap().permissions().mode() & 0o777
	};
	mode(person.socket()).xpect_eq(0o600);
	mode(person.path("state/beet")).xpect_eq(0o700);

	person.write(
		shell.key,
		"PS1=; stty -echo; sleep 1021 & echo background $!; for i in \
		 {1..400}; do echo line$i; sleep 0.01; done; echo finis''hed\n",
	);
	let mut reading = person.read(shell.key, 0);
	reading.until("line20\r\n");
	let mut entries = reading.kill();
	let background = printed(&entries)
		.lines()
		.find_map(|line| line.strip_prefix("background "))
		.unwrap()
		.trim()
		.parse::<u32>()
		.unwrap();
	// killed as it shows what the foreground job is printing
	person.shows(shell.key, "line");
	process_ext::is_running(pid).xpect_true();
	process_ext::is_running(background).xpect_true();

	let cursor = entries.last().unwrap().seq;
	let mut reading = person.read(shell.key, cursor);
	reading.until("finished\r\n");
	entries.extend(reading.kill());
	entries
		.iter()
		.map(|entry| entry.seq)
		.collect::<Vec<_>>()
		.xpect_eq((1..=entries.last().unwrap().seq).collect::<Vec<_>>());
	printed(&entries)
		.lines()
		.filter(|line| line.starts_with("line"))
		.map(|line| line.trim_end().to_string())
		.collect::<Vec<_>>()
		.xpect_eq(
			(1..=400)
				.map(|num| format!("line{num}"))
				.collect::<Vec<_>>(),
		);

	// its page is found as it was left, by a runtime started again too
	for _ in 0..2 {
		person.shows(shell.key, "finished");
	}

	let listed = person.list();
	listed.len().xpect_eq(1);
	listed[0].pid.xpect_eq(Some(pid));
	person.ask(&[&format!("shell/end/{}", shell.key)]).unwrap();
	until("left", || {
		!process_ext::is_running(holder) && !person.socket().exists()
	});
	process_ext::is_running(pid).xpect_false();
	process_ext::is_running(background).xpect_false();
}

/// A holder killed ends what it held, tells whoever was reading, and the next
/// shell has a new one.
#[beet::test(timeout_ms = 60_000)]
fn tells_of_a_killed_holder() {
	let person = Person::new();
	let shell = person.open();
	let holder = parent(shell.pid.unwrap());
	let mut reading = person.read(shell.key, 0);
	person.write(shell.key, "echo he''re\n");
	reading.until("here\r\n");
	Command::new("kill")
		.args(["-9", &holder.to_string()])
		.status()
		.unwrap()
		.success()
		.xpect_true();
	while reading.next().is_some() {}
	let PtyEvent::Ended(exit) = &reading.entries.last().unwrap().event else {
		panic!("told nothing: {:?}", reading.entries.last());
	};
	exit.failure
		.as_ref()
		.unwrap()
		.as_str()
		.xpect_contains("gone");
	until("hung up", || !process_ext::is_running(shell.pid.unwrap()));
	person.list().xpect_empty();

	let next = person.open();
	parent(next.pid.unwrap()).xpect_not_eq(holder);
	person.ask(&["shell/end-all"]).unwrap();
	process_ext::is_running(next.pid.unwrap()).xpect_false();
	person.socket().exists().xpect_false();
}

/// A holder a service keeps is waited for and never started, stays with
/// nothing in it, and ends its shells alone when told to end them all.
#[beet::test(timeout_ms = 60_000)]
fn keeps_to_a_services_holder() {
	let person = Person::new();
	person.declare(r#"held="service""#);
	person
		.ask(&["shell/open"])
		.unwrap_err()
		.xpect_contains("which this machine keeps as a service");
	person.socket().exists().xpect_false();

	let mut service = person
		.beet("serving", &["--server=holder"])
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.spawn()
		.unwrap();
	let shell = person.open();
	parent(shell.pid.unwrap()).xpect_eq(service.id());
	person.ask(&[&format!("shell/end/{}", shell.key)]).unwrap();
	let shell = person.open();
	parent(shell.pid.unwrap()).xpect_eq(service.id());
	person.ask(&["shell/end-all"]).unwrap();
	process_ext::is_running(shell.pid.unwrap()).xpect_false();
	person.list().xpect_empty();
	service.try_wait().unwrap().xpect_none();
	service.kill().unwrap();
	service.wait().unwrap();
}

/// A holder of another version is named with what it holds, never spoken to
/// but to end them.
#[beet::test(timeout_ms = 60_000)]
fn names_another_versions_shells() {
	let person = Person::new();
	std::fs::create_dir(person.path("state/beet")).unwrap();
	let listener = UnixListener::bind(person.socket()).unwrap();
	let (asked, asks) = std::sync::mpsc::channel();
	std::thread::spawn(move || {
		for stream in listener.incoming() {
			let mut stream = stream.unwrap();
			stream
				.write_all(
					br#"{"version":0,"sessions":[{"key":"3kzzzzzzzzz22","owner":"\"package\"","command":"vim"},{"key":"3kzzzzzzzzy22","owner":"{\"account\":\"did:web:ada.example\"}","command":"top"}],"since":"then"}"#,
				)
				.unwrap();
			stream.write_all(b"\n").unwrap();
			let mut ask = String::new();
			std::io::BufReader::new(&stream).read_line(&mut ask).ok();
			if !ask.is_empty() {
				stream.write_all(b"{\"Ok\":{\"stops\":false}}\n").unwrap();
				asked.send(ask).ok();
			}
		}
	});
	for ask in ["shell/open", "shell/list", "shell/read/3kzzzzzzzzz22"] {
		let refused = person.ask(&[ask]).unwrap_err();
		refused.as_str().xpect_contains("another version");
		refused.as_str().xpect_contains("3kzzzzzzzzz22 (`vim`)");
	}
	asks.try_recv().xpect_err();
	person.ask(&["shell/end-all"]).unwrap();
	asks.try_recv().unwrap().xpect_eq("\"end_all\"\n");
	std::fs::remove_file(person.socket()).unwrap();
}

/// REGRESSION: a runtime sent `SIGTERM` died there and then, so a service
/// stopped left its socket behind. It exits as it does when asked to, and
/// whoever started it is told of the signal.
#[beet::test(timeout_ms = 60_000)]
fn ends_as_asked_by_a_signal() {
	use std::os::unix::process::ExitStatusExt;
	let person = Person::new();
	let mut holder = person
		.beet("serving", &["--server=holder"])
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.spawn()
		.unwrap();
	until("listened", || person.socket().exists());
	Command::new("kill")
		.arg(holder.id().to_string())
		.status()
		.unwrap()
		.success()
		.xpect_true();
	holder.wait().unwrap().signal().xpect_eq(Some(15));
	person.socket().exists().xpect_false();
}
