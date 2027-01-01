//! The `beet` this package builds, launched on an entry: two commands of one at
//! once, one that cannot load, and one in production beside one that is not.
#![cfg(unix)]
beet::test_main!();

use beet::prelude::*;
use std::process::Command;
use std::process::Output;
use std::process::Stdio;

/// A package a command line asks, in a folder of its own.
struct Launched {
	home: TempDir,
}

impl Launched {
	/// The package of `files`, each its path and text.
	fn new(files: &[(&str, &str)]) -> Self {
		let home = TempDir::new().unwrap();
		for (path, text) in files {
			fs_ext::write(home.join(path), text).unwrap();
		}
		Self { home }
	}

	/// `beet` on its entry, given `args` and no input.
	fn beet(&self, args: &[&str]) -> Command {
		let mut beet = Command::new(env!("CARGO_BIN_EXE_beet"));
		beet.args(args)
			.current_dir(self.home.as_str())
			.env("HOME", self.home.as_str())
			.stdin(Stdio::null())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped());
		beet
	}
}

/// What `output` answered, its process having succeeded.
fn answer(output: Output) -> String {
	if !output.status.success() {
		panic!("{}", String::from_utf8_lossy(&output.stderr));
	}
	String::from_utf8(output.stdout).unwrap()
}

/// One verb piped into another of the same entry delivers, whether the entry
/// was compiled before or both find it to compile.
#[beet::test]
fn a_verb_is_piped_into_another() {
	// `say` answers after a moment, `hear` what it is given
	let verbs = Launched::new(&[(
		"main.bsx",
		r#"<CliServer {CallOnReady}>
<Router>
	<Route path="say" {ExchangeSequence}>
		<Command exe="sh" args=["-c", "sleep 1; echo a token"] {OutcomeOverload}/>
	</Route>
	<Route path="hear" {ExchangeSequence}>
		<Command exe="cat" {OutcomeOverload}/>
	</Route>
</Router>
</CliServer>"#,
	)]);
	for _ in ["to compile", "compiled"] {
		let mut say = verbs.beet(&["say"]).spawn().unwrap();
		let hear = verbs
			.beet(&["hear"])
			.stdin(say.stdout.take().unwrap())
			.output()
			.unwrap();
		answer(hear).xpect_contains("a token");
		say.wait().unwrap().success().xpect_true();
	}
}

/// REGRESSION: every command of an entry whose routes clash waited forever,
/// saying nothing. Each ends, naming both routes.
#[beet::test]
fn clashing_routes_end_every_command() {
	let board = Launched::new(&[
		("board.md", "one"),
		("board.html", "<p>two</p>"),
		(
			"main.bsx",
			r#"<CliServer {CallOnReady}><Router>
	<Route path="check" {Check}/>
	<Route path="serve" {HttpServer}><Router>
		<RoutesFolder src="."/>
	</Router></Route>
</Router></CliServer>"#,
		),
	]);
	for args in [&["check", "."][..], &["serve", "--port=0"], &["--help"]] {
		let output = board.beet(args).output().unwrap();
		output.status.success().xpect_false();
		String::from_utf8(output.stderr)
			.unwrap()
			.xpect_contains("the page `board.md` of `<RoutesFolder>`")
			.xpect_contains("the page `board.html` of `<RoutesFolder>`")
			.xpect_contains("both answer `/board`");
	}
}

/// A production launch answers a draft as no page at all, asked for by its
/// url, by an island it holds or at its file in the package, which lists it
/// nowhere, where any other launch shows it to whoever is writing it.
#[beet::test]
fn a_draft_is_no_page_in_production() {
	let shop = Launched::new(&[
		(
			"main.bsx",
			r#"<Package name="shop" version="0.1.0"/>
<CliServer {CallOnReady}>
<Router>
	<RoutesFolder src="routes"/>
	<ServerIslands/>
	<Route path="package" {ServePackage}/>
</Router>
</CliServer>"#,
		),
		("routes/hours.md", "open until nine"),
		(
			"routes/plans.md",
			r#"+++
[DocMeta]
draft = true
+++

nobody announced this

<ServerIsland name="tally"><p>nine plans</p></ServerIsland>
"#,
		),
	]);
	for (address, text, is_draft) in [
		("hours", "open until nine", false),
		("plans", "nobody announced this", true),
		("_server-islands/plans/tally", "nine plans", true),
		("package/routes/hours.md", "open until nine", false),
		("package/routes/plans.md", "nobody announced this", true),
	] {
		for stage in ["dev", "prod"] {
			let asked = shop
				.beet(&[address, &format!("--stage={stage}")])
				.output()
				.unwrap();
			match is_draft && stage == "prod" {
				true => {
					asked.status.success().xpect_false();
					String::from_utf8([asked.stdout, asked.stderr].concat())
						.unwrap()
						.xnot()
						.xpect_contains(text);
				}
				false => {
					answer(asked).xpect_contains(text);
				}
			}
		}
	}
	for (stage, is_listed) in [("dev", true), ("prod", false)] {
		let listed = shop
			.beet(&["package/routes", "--list", &format!("--stage={stage}")])
			.output()
			.unwrap()
			.xmap(answer);
		listed.contains("hours.md").xpect_true();
		listed.contains("plans.md").xpect_eq(is_listed);
	}
}
