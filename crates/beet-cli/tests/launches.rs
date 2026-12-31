//! The `beet` this package builds, launched on an entry: two commands of one at
//! once, and one that cannot load.
#![cfg(unix)]
beet::test_main!();

use beet::prelude::*;
use std::process::Command;
use std::process::Output;
use std::process::Stdio;

/// A package of verbs: `say` answers after a moment, `hear` answers what it is
/// given.
struct Verbs {
	home: TempDir,
}

/// `beet` on the entry in `home`, given `args` and no input.
fn beet(home: &TempDir, args: &[&str]) -> Command {
	let mut beet = Command::new(env!("CARGO_BIN_EXE_beet"));
	beet.args(args)
		.current_dir(home.as_str())
		.env("HOME", home.as_str())
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped());
	beet
}

impl Verbs {
	fn new() -> Self {
		let verbs = Self {
			home: TempDir::new().unwrap(),
		};
		fs_ext::write(
			verbs.home.join("main.bsx"),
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
		)
		.unwrap();
		verbs
	}

	/// The verb `name`, given nothing.
	fn verb(&self, name: &str) -> Command { beet(&self.home, &[name]) }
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
	let verbs = Verbs::new();
	for _ in ["to compile", "compiled"] {
		let mut say = verbs.verb("say").spawn().unwrap();
		let hear = verbs
			.verb("hear")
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
	let home = TempDir::new().unwrap();
	for (path, text) in [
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
	] {
		fs_ext::write(home.join(path), text).unwrap();
	}
	for args in [&["check", "."][..], &["serve", "--port=0"], &["--help"]] {
		let output = beet(&home, args).output().unwrap();
		output.status.success().xpect_false();
		String::from_utf8(output.stderr)
			.unwrap()
			.xpect_contains("the page `board.md` of `<RoutesFolder>`")
			.xpect_contains("the page `board.html` of `<RoutesFolder>`")
			.xpect_contains("both answer `/board`");
	}
}
