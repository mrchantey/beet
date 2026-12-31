//! Prints a Rust file's outline as JSON: `outliner [--tests] < file.rs`.
//! `--tests` says the whole file is test code.
mod outline;

use outline::Outline;
use std::io::Read;

fn main() {
	let mut source = String::new();
	std::io::stdin().read_to_string(&mut source).unwrap();
	let all_tests = std::env::args().any(|arg| arg == "--tests");
	let outline = Outline::parse(&source, all_tests);
	println!("{}", serde_json::to_string(&outline).unwrap());
}
