/// An interactive bash with job control, reading nothing of a person's own,
/// for a test of whatever runs one on a terminal: how it is started, and what
/// it is typed so that all it prints is what it was asked to run.
///
/// ```
/// # use beet_core::prelude::*;
/// TestShell::run("pwd").xpect_eq("pwd; echo do''ne\n");
/// TestShell::answer("/tmp\r\ndone\r\n").xpect_eq("/tmp");
/// ```
pub struct TestShell;

impl TestShell {
	/// The program.
	pub const COMMAND: &'static str = "bash";
	/// What it is given.
	pub const ARGS: [&'static str; 4] =
		["--norc", "--noprofile", "--noediting", "-i"];
	/// Typed first: it prints no prompt and no echo of what it is typed, and
	/// says [`READY`](Self::READY).
	pub const QUIET: &'static str = "stty -echo; PS1=; echo rea''dy\n";
	/// What it prints once [quiet](Self::QUIET).
	pub const READY: &'static str = "ready\r\n";
	/// What it prints after all it was [asked to run](Self::run) has.
	pub const DONE: &'static str = "done\r\n";

	/// It as a tag's attributes, ie `<Shell/>`'s.
	pub fn attributes() -> String {
		format!("command={:?} args={:?}", Self::COMMAND, Self::ARGS)
	}

	/// Typed to have it run `command` and say it is [done](Self::DONE), the
	/// quotes keeping what is typed from reading as what is printed.
	pub fn run(command: &str) -> String { format!("{command}; echo do''ne\n") }

	/// What a command printed, read up to its [`DONE`](Self::DONE).
	pub fn answer(printed: &str) -> String {
		printed.trim_end_matches(Self::DONE).trim().to_string()
	}
}
