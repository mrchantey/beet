use super::*;
use beet::prelude::*;

/// What a change did to a source folder, by symbol and page in place of
/// line: each symbol added, removed, moved, renamed or changed with its
/// signature and the first sentence of its docs, by module, public before
/// private, after the list of every public name it adds. A symbol whose body
/// alone changed is named with its line counts, a page by its title, and
/// tests, snapshots and generated files are counted.
///
/// Compares two folders of sources as they stand, never git's: a revision is
/// one once written out, ie by `git archive`. What each folder's own
/// `.gitignore` files leave out is skipped, a file git tracks regardless among
/// it. A link opens its line in the editor, in the folder as it is, where a
/// symbol gone from it opens the file that held it.
///
/// Reads Rust. The answer is markdown.
///
/// ```sh
/// git archive main | tar -x --one-top-level=/tmp/before
/// beet concept-diff . --before=/tmp/before
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn ConceptDiff(
	/// The folder as it is.
	#[param(path, rest)]
	after: SmolPath,
	/// The folder as it was.
	#[param]
	before: SmolPath,
) -> Result<Response> {
	let (before, after) =
		(SourceTree::open(&before)?, SourceTree::open(&after)?);
	let diff = SourceTreeDiff::new(&before, &after)?;
	Response::ok_body(
		ConceptDiffMarkdown::new(&before, &after, &diff).to_string(),
		MediaType::Markdown,
	)
	.xok()
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	fn folder(files: &[(&str, &str)]) -> TempDir {
		let temp = TempDir::new().unwrap();
		for (path, text) in files {
			fs_ext::write(format!("{}/{path}", temp.path()), text).unwrap();
		}
		temp
	}

	async fn exchange(args: &str) -> Response {
		let mut world = crate::commands::render_world();
		let host = world
			.spawn((Router, children![route::new("concept-diff", ConceptDiff)]))
			.id();
		world
			.entity_mut(host)
			.call::<Request, Response>(Request::from_cli_args(CliArgs::parse(
				args,
			)))
			.await
			.unwrap()
	}

	const MANIFEST: &str = "[package]\nname = \"corner-shop\"\n";

	/// Every part of a change is told: a symbol, a page renamed, a test, a
	/// snapshot and a file of no kind, and nothing an ignore file leaves out.
	#[beet::test]
	async fn tells_a_change_by_symbol_and_page() {
		let before = folder(&[
			("Cargo.toml", MANIFEST),
			(".gitignore", "/target\n"),
			("src/lib.rs", "pub mod till;\n#[cfg(test)]\nmod checks;\n"),
			(
				"src/till.rs",
				"/// Rings.\npub fn ring(count: u32) { beep() }\npub fn shut() {}\n",
			),
			("src/checks.rs", "#[test]\nfn rings() {}\n"),
			("target/out.rs", "pub fn built() {}\n"),
			("docs/till.md", "# The till\n\nIt rings.\nIt shuts.\n"),
		]);
		let after = folder(&[
			("Cargo.toml", MANIFEST),
			(".gitignore", "/target\n"),
			(
				"src/lib.rs",
				"pub mod till;\n#[cfg(test)]\nmod checks;\n#[cfg(not(test))]\npub fn wake() {}\n#[cfg(any(test, unix))]\npub fn doze() {}\n",
			),
			(
				"src/till.rs",
				"/// Rings.\npub fn ring(count: u64) { beep() }\n/// Holds coins.\npub struct Drawer { pub coins: u32, key: u8 }\nstruct Tray;\nimpl Tray { pub fn lift() {} }\n",
			),
			(
				"src/checks.rs",
				"#[test]\nfn rings() {}\n#[test]\nfn holds() {}\n",
			),
			("target/out.rs", "pub fn rebuilt() {}\n"),
			("guide/till.md", "# The till\n\nIt rings.\nIt shuts.\n"),
			("src/snapshots/till.rs/ring.snap", "beep\n"),
			("justfile", "ring:\n"),
		]);
		let response = exchange(&format!(
			"concept-diff {} --before={}",
			after.path(),
			before.path()
		))
		.await;
		response.status().is_success().xpect_true();
		let text = response.unwrap_str().await;
		let link = |file: &str, line: u32| {
			EditorLink::new(format!("{}/{file}", after.path()), line)
		};
		text.as_str()
			.xpect_contains(&format!(
				"- [corner_shop::till]({}): Drawer {{coins}}\n",
				link("src/till.rs", 1)
			))
			// built outside a test too
			.xpect_contains(&format!(
				"- [corner_shop]({}): wake, doze\n",
				link("src/lib.rs", 1)
			))
			.xpect_contains(&format!(
				"- `>` [guide/till.md]({}) The till, renamed from `docs/till.md`",
				link("guide/till.md", 1)
			))
			.xpect_contains(
				"```diff\n- pub fn ring(count: u32)\n+ pub fn ring(count: u64)\n```\nRings.",
			)
			.xpect_contains(
				"```rust\npub struct Drawer {\n    pub coins: u32,\n    key: u8,\n}\n```\nHolds coins.",
			)
			// gone, so its file opens in the folder as it is
			.xpect_contains(&format!(
				"`-` [`shut`]({}) fn",
				link("src/till.rs", 2)
			))
			.xpect_contains("tests 1 added (`holds`)")
			.xpect_contains("Snapshots 1 added")
			.xpect_contains("[justfile]")
			.xnot()
			.xpect_contains("built");
	}

	#[beet::test]
	async fn refuses_a_folder_that_is_not_there() {
		exchange("concept-diff /nowhere/after --before=/nowhere/before")
			.await
			.status()
			.xpect_eq(StatusCode::BAD_REQUEST);
	}
}
