use super::*;
use beet::prelude::*;
use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;

/// A [`SourceTreeDiff`] as markdown: the public names it adds, one line a module,
/// each page, then a section a module, folded, its public symbols open and
/// its private ones folded beneath them.
pub(super) struct ConceptDiffMarkdown<'a> {
	before: &'a Path,
	after: &'a Path,
	diff: &'a SourceTreeDiff,
}

impl fmt::Display for ConceptDiffMarkdown<'_> {
	fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
		let mut lines = self.header();
		lines.extend(self.body());
		// where it says how long it is
		let length = lines.len().to_string();
		for line in lines {
			writeln!(formatter, "{}", line.replace(Self::LENGTH, &length))?;
		}
		Ok(())
	}
}

impl<'a> ConceptDiffMarkdown<'a> {
	const LEGEND: &'static str =
		"`+` added, `-` removed, `~` changed, `>` moved or renamed.";
	/// Stands for how many lines were printed until they are.
	const LENGTH: &'static str = "\u{0}";
	/// How wide a signature runs before each param takes a line.
	const WIDTH: usize = 96;

	pub fn new(
		before: &'a SourceTree,
		after: &'a SourceTree,
		diff: &'a SourceTreeDiff,
	) -> Self {
		Self {
			before: &before.root,
			after: &after.root,
			diff,
		}
	}

	/// The url opening `path` in the editor, from a browser too.
	fn url(&self, path: &str, line: u32) -> String {
		EditorLink::new(self.after.join(path).to_string_lossy(), line)
			.to_string()
	}

	fn symbol_url(&self, symbol: &PlacedSymbol) -> String {
		self.url(&symbol.path, symbol.line)
	}

	fn symbol_link(&self, symbol: &PlacedSymbol) -> String {
		format!("[`{}`]({})", symbol.name(), self.symbol_url(symbol))
	}

	/// What changed in counts, the line diff's beside this one's.
	fn header(&self) -> Vec<String> {
		let modules = &self.diff.outline.modules;
		let symbols = modules
			.iter()
			.flat_map(|module| &module.symbols)
			.collect::<Vec<_>>();
		let statuses = [
			DiffStatus::Added,
			DiffStatus::Removed,
			DiffStatus::Changed,
			DiffStatus::Moved,
			DiffStatus::Renamed,
		]
		.into_iter()
		.filter_map(|status| {
			match symbols.iter().filter(|diff| diff.status == status).count() {
				0 => None,
				count => format!("{count} {}", word(status)).xsome(),
			}
		})
		.collect::<Vec<_>>()
		.join(", ");
		let mut counts = vec![format!(
			"{} in {}{}",
			counted(symbols.len(), "symbol"),
			counted(
				modules
					.iter()
					.filter(|module| module.path.is_some())
					.count(),
				"module"
			),
			match statuses.is_empty() {
				true => String::new(),
				false => format!(" ({statuses})"),
			}
		)];
		counts.extend(bodies(
			modules.iter().map(|it| it.bodies.len()).sum::<usize>(),
		));
		for (count, noun) in [
			(
				modules.iter().map(|it| it.tests.len()).sum::<usize>(),
				"test",
			),
			(self.diff.pages.len(), "page"),
		] {
			if count > 0 {
				counts.push(counted(count, noun));
			}
		}
		vec![
			format!(
				"# Concept diff: `{}` to `{}`",
				self.before.display(),
				self.after.display()
			),
			String::new(),
			format!(
				"{}. {} lines here against the line diff's +{} -{} in {}.",
				counts.join(", "),
				Self::LENGTH,
				self.diff.gained,
				self.diff.lost,
				counted(self.diff.files, "file"),
			),
			String::new(),
			Self::LEGEND.into(),
			String::new(),
		]
	}

	fn body(&self) -> Vec<String> {
		let modules = &self.diff.outline.modules;
		let mut out = Vec::new();
		out.extend(section(
			"## New public names",
			modules
				.iter()
				.filter_map(|module| self.new_names(module))
				.collect(),
		));
		out.extend(section(
			"## Pages",
			self.diff.pages.iter().map(|file| self.file(file)).collect(),
		));
		// a module with a symbol to show, or whose document came or went
		let is_told = |module: &&ModuleDiff| {
			!module.symbols.is_empty() || module.status != ModuleStatus::Kept
		};
		for module in modules.iter().filter(is_told) {
			out.extend(self.module(module));
		}
		// one with only something to note, a snapshot's module among them
		let mut minor = modules
			.iter()
			.filter(|module| !is_told(module))
			.map(|module| {
				(
					module.name.clone(),
					self.heading(module),
					self.notes(module),
				)
			})
			.filter(|(_, _, notes)| !notes.is_empty())
			.collect::<Vec<_>>();
		let known = modules.iter().map(|it| &it.name).collect::<BTreeSet<_>>();
		let snapshots_alone = self
			.diff
			.snapshots
			.iter()
			.filter_map(|(module, ..)| module.as_ref())
			.filter(|module| !known.contains(module))
			.collect::<BTreeSet<_>>();
		minor.extend(snapshots_alone.into_iter().map(|module| {
			(
				module.clone(),
				module.to_string(),
				self.snapshots(Some(module)).into_iter().collect(),
			)
		}));
		minor.sort_by(|first, second| first.0.cmp(&second.0));
		out.extend(section(
			"## Bodies, docs, tests and snapshots alone",
			minor
				.into_iter()
				.map(|(_, heading, notes)| {
					format!("- {heading}: {}", notes.join("; "))
				})
				.collect(),
		));
		// one whose symbols are all as they were
		let quiet = modules
			.iter()
			.filter(|module| !is_told(module) && self.notes(module).is_empty())
			.filter_map(|module| {
				let url = self.url(module.path.as_ref()?, 1);
				format!("[`{}`]({url})", module.name).xsome()
			})
			.collect::<Vec<_>>();
		if !quiet.is_empty() {
			out.push(format!(
				"Changed in no symbol, ie an import, a comment or a macro called: {}",
				quiet.join(", ")
			));
			out.push(String::new());
		}
		// the files that are none of it
		let mut others = self
			.diff
			.others
			.iter()
			.map(|file| self.file(file))
			.collect::<Vec<_>>();
		let mut tail = Vec::new();
		if let Some(snapshots) = self.snapshots(None) {
			tail.push(sentence(&snapshots));
		}
		if !self.diff.generated.is_empty() {
			let files = self
				.diff
				.generated
				.iter()
				.map(|file| format!("`{}`{}", file.path, line_counts(file)))
				.collect::<Vec<_>>();
			tail.push(format!("Generated: {}", files.join(", ")));
		}
		if !others.is_empty() && !tail.is_empty() {
			others.push(String::new());
		}
		others.extend(tail);
		if !others.is_empty() {
			out.extend(["## Other files".to_string(), String::new()]);
			out.extend(others);
		}
		while out.last().is_some_and(String::is_empty) {
			out.pop();
		}
		out
	}

	/// The public names `module` gains on one line, a type with its public
	/// members.
	fn new_names(&self, module: &ModuleDiff) -> Option<String> {
		let names = module
			.symbols
			.iter()
			.filter(|diff| diff.symbol.is_public())
			.filter(|diff| !diff.symbol.container_private)
			.filter(|diff| !is_declaration(&diff.symbol))
			.flat_map(|diff| {
				let name = diff.symbol.name();
				match diff.status {
					DiffStatus::Added | DiffStatus::Renamed => {
						let members = diff
							.symbol
							.members
							.iter()
							.filter(|member| member.symbol.public)
							.map(|member| member.symbol.name.as_str())
							.collect::<Vec<_>>()
							.join(", ");
						match members.is_empty() {
							true => vec![name],
							false => vec![format!("{name} {{{members}}}")],
						}
					}
					_ => diff
						.members
						.iter()
						.filter(|member| {
							member.status == DiffStatus::Added
								&& member.symbol.symbol.public
						})
						.map(|member| {
							format!("{name}::{}", member.symbol.symbol.name)
						})
						.collect(),
				}
			})
			.collect::<Vec<_>>()
			.join(", ");
		match names.is_empty() {
			true => None,
			false => format!("- {}: {names}", self.heading(module)).xsome(),
		}
	}

	fn file(&self, file: &FileDiff) -> String {
		let title = match file.title.is_empty() {
			true => String::new(),
			false => format!(" {}", file.title),
		};
		let before = file
			.before
			.as_ref()
			.map(|before| format!(", renamed from `{before}`"))
			.unwrap_or_default();
		format!(
			"- `{}` [{}]({}){title}{before}{}",
			mark(file.status),
			file.path,
			self.url(&file.path, 1),
			line_counts(file)
		)
	}

	fn heading(&self, module: &ModuleDiff) -> String {
		match &module.path {
			Some(path) => format!("[{}]({})", module.name, self.url(path, 1)),
			None => module.name.to_string(),
		}
	}

	/// One module, folded: its public symbols, its private ones folded, then
	/// its notes.
	fn module(&self, module: &ModuleDiff) -> Vec<String> {
		let rank = |diff: &SymbolDiff| match diff.status {
			DiffStatus::Added => 0,
			DiffStatus::Moved | DiffStatus::Renamed => 1,
			DiffStatus::Changed => 2,
			DiffStatus::Removed => 3,
		};
		let mut symbols = module.symbols.iter().collect::<Vec<_>>();
		symbols.sort_by_key(|diff| (rank(diff), diff.symbol.line));
		let (public, private): (Vec<_>, Vec<_>) = symbols
			.into_iter()
			.partition(|diff| diff.symbol.is_public());
		let mut out = vec![
			"<details open>".to_string(),
			format!(
				"<summary><h2>{}</h2></summary>",
				self.module_summary(module, public.len(), private.len())
			),
			String::new(),
		];
		if !module.summary.is_empty() {
			out.extend([module.summary.clone(), String::new()]);
		}
		out.extend(public.into_iter().flat_map(|diff| self.symbol(diff)));
		if !private.is_empty() {
			out.extend([
				"<details>".to_string(),
				format!(
					"<summary>{}</summary>",
					counted(private.len(), "private symbol")
				),
				String::new(),
			]);
			out.extend(private.into_iter().flat_map(|diff| self.symbol(diff)));
			out.extend(["</details>".to_string(), String::new()]);
		}
		for note in self.notes(module) {
			out.extend([sentence(&note), String::new()]);
		}
		out.extend(["</details>".to_string(), String::new()]);
		out
	}

	/// What a folded module says of itself: its name linked, what happened to
	/// it and its counts.
	fn module_summary(
		&self,
		module: &ModuleDiff,
		public: usize,
		private: usize,
	) -> String {
		let name =
			format!("<code>{}</code>", html_ext::escape_text(&module.name));
		let name = match &module.path {
			Some(path) => format!(
				"<a href=\"{}\">{name}</a>",
				html_ext::escape_attribute(&self.url(path, 1))
			),
			None => name,
		};
		let status = match &module.status {
			ModuleStatus::Kept => None,
			ModuleStatus::Added => Some("new".to_string()),
			ModuleStatus::Removed => Some("removed".to_string()),
			ModuleStatus::Renamed {
				path,
				module: before,
			} => match *before == module.name {
				true => format!("file renamed from `{path}`"),
				false => format!("renamed from `{before}`"),
			}
			.xsome(),
		};
		let status = status
			.into_iter()
			.chain(module.has_errors.then(|| "parsed with errors".into()))
			.collect::<Vec<_>>()
			.join(", ");
		let counts = [
			(public > 0).then(|| format!("{public} public")),
			(private > 0).then(|| format!("{private} private")),
			bodies(module.bodies.len()),
			(!module.tests.is_empty())
				.then(|| counted(module.tests.len(), "test")),
		]
		.into_iter()
		.flatten()
		.collect::<Vec<_>>()
		.join(", ");
		let mut out = name;
		if !status.is_empty() {
			out.push_str(&format!(" ({status})"));
		}
		if !counts.is_empty() {
			out.push_str(&format!(": {counts}"));
		}
		out
	}

	/// What a change did to `module` beneath its symbols, a clause a kind.
	fn notes(&self, module: &ModuleDiff) -> Vec<String> {
		let mut notes = Vec::new();
		let join = |links: Vec<String>| links.join(", ");
		for status in [DiffStatus::Added, DiffStatus::Removed] {
			let links = module
				.implementations
				.iter()
				.filter(|diff| diff.status == status)
				.map(|diff| self.symbol_link(&diff.symbol))
				.collect::<Vec<_>>();
			if !links.is_empty() {
				notes.push(format!(
					"trait impls {} {}",
					word(status),
					join(links)
				));
			}
		}
		if !module.docs.is_empty() {
			let links =
				module.docs.iter().map(|symbol| self.symbol_link(symbol));
			notes.push(format!(
				"docs edited past the first sentence {}",
				join(links.collect())
			));
		}
		if !module.bodies.is_empty() {
			let mut bodies = module.bodies.iter().collect::<Vec<_>>();
			bodies.sort_by_key(|body| body.symbol.line);
			let links = bodies.into_iter().map(|body| {
				format!(
					"{} (+{} -{})",
					self.symbol_link(&body.symbol),
					body.gained,
					body.lost
				)
			});
			notes.push(format!("bodies changed {}", join(links.collect())));
		}
		let mut tests =
			[DiffStatus::Added, DiffStatus::Removed, DiffStatus::Changed]
				.into_iter()
				.filter_map(|status| {
					let names = module
						.tests
						.iter()
						.filter(|(told, _)| *told == status)
						.map(|(_, name)| format!("`{name}`"))
						.collect::<Vec<_>>();
					(!names.is_empty()).then(|| {
						format!(
							"{} {} ({})",
							names.len(),
							word(status),
							names.join(", ")
						)
					})
				})
				.collect::<Vec<_>>();
		if module.test_symbols > 0 {
			tests.push(format!(
				"{} changed",
				counted(module.test_symbols, "other symbol")
			));
		}
		if !tests.is_empty() {
			notes.push(format!("tests {}", join(tests)));
		}
		notes.extend(self.snapshots(Some(&module.name)));
		notes
	}

	/// How many snapshots of `module` changed, `None` where none did.
	fn snapshots(&self, module: Option<&SmolStr>) -> Option<String> {
		let counts = self
			.diff
			.snapshots
			.iter()
			.filter(|(of, ..)| of.as_ref() == module)
			.map(|(_, status, count)| format!("{count} {}", word(*status)))
			.collect::<Vec<_>>();
		(!counts.is_empty()).then(|| format!("snapshots {}", counts.join(", ")))
	}

	/// One symbol: a line naming and linking it, its signature fenced, then
	/// the first sentence of its docs.
	fn symbol(&self, diff: &SymbolDiff) -> Vec<String> {
		let symbol = &diff.symbol;
		let (mark, url) = (mark(diff.status), self.symbol_url(symbol));
		if is_declaration(symbol) {
			return vec![
				format!("`{mark}` [`{}`]({url})", symbol.symbol.signature),
				String::new(),
			];
		}
		// what it was, where it is known by another name
		let origin = match (diff.status, &diff.before) {
			(DiffStatus::Moved, Some(before)) => {
				format!(", moved from `{}`", before.module)
			}
			(DiffStatus::Renamed, Some(before)) => {
				match before.module == symbol.module {
					true => format!(", renamed from `{}`", before.name()),
					false => format!(
						", renamed from `{}::{}`",
						before.module,
						before.name()
					),
				}
			}
			_ => String::new(),
		};
		let mut out = vec![format!(
			"`{mark}` [`{}`]({url}) {}{origin}",
			symbol.name(),
			keyword(symbol)
		)];
		out.extend(Self::fence(diff));
		if diff.status != DiffStatus::Removed {
			let summary = match symbol.symbol.summary() {
				summary if !summary.is_empty() => Some(summary),
				_ if symbol.is_public()
					&& symbol.symbol.implements().is_none() =>
				{
					Some("**no doc**".to_string())
				}
				_ => None,
			};
			let remark = diff.doc.map(|doc| {
				match doc {
					DocChange::Added => "(doc is new)",
					DocChange::Reworded => "(doc reworded)",
					DocChange::Edited => "(doc edited past its first sentence)",
				}
				.to_string()
			});
			let said = summary.into_iter().chain(remark).collect::<Vec<_>>();
			if !said.is_empty() {
				out.push(said.join(" "));
			}
		}
		out.push(String::new());
		out
	}

	/// The signature of a symbol fenced: as it is, or against what it was
	/// where that differs, a type that is new with its members and one that
	/// changed with those that did.
	fn fence(diff: &SymbolDiff) -> Vec<String> {
		let symbol = &diff.symbol;
		let declared = Self::declared(symbol);
		let is_new = diff.status == DiffStatus::Added;
		let before = diff
			.before
			.as_ref()
			.filter(|_| diff.reshaped || !diff.members.is_empty());
		let Some(before) = before else {
			let mut out = vec!["```rust".to_string()];
			out.extend(derives(symbol));
			out.extend(declared);
			if is_new && !symbol.members.is_empty() {
				open_brace(&mut out);
				out.extend(
					symbol
						.members
						.iter()
						.flat_map(|member| Self::member(member, true)),
				);
				out.push("}".into());
			}
			out.push("```".into());
			return out;
		};
		let prefixed = |prefix: &str, lines: Vec<String>| {
			lines
				.into_iter()
				.map(|line| format!("{prefix} {line}"))
				.collect::<Vec<_>>()
		};
		let mut out = vec!["```diff".to_string()];
		match diff.reshaped {
			true => {
				let (lost, gained) = attribute_changes(before, symbol);
				out.extend(prefixed("-", lost));
				out.extend(prefixed("+", gained));
				match Self::declared(before) == declared {
					true => out.extend(prefixed(" ", declared)),
					false => {
						out.extend(prefixed("-", Self::declared(before)));
						out.extend(prefixed("+", declared));
					}
				}
			}
			false => {
				out.extend(prefixed(" ", derives(symbol)));
				out.extend(prefixed(" ", declared));
			}
		}
		if !diff.members.is_empty() {
			open_brace(&mut out);
			for member in &diff.members {
				let mut now = Self::member(&member.symbol, true);
				match (member.status, &member.before) {
					(DiffStatus::Added, _) => out.extend(prefixed("+", now)),
					(DiffStatus::Changed, Some(before)) if member.reshaped => {
						let indented = |lines: Vec<String>| {
							lines
								.into_iter()
								.map(|line| format!("    {line}"))
								.collect::<Vec<_>>()
						};
						let (lost, gained) =
							attribute_changes(before, &member.symbol);
						out.extend(prefixed("-", indented(lost)));
						out.extend(prefixed("+", indented(gained)));
						let itself = now.split_off(now.len() - 1);
						let was = Self::member(before, false);
						match was == itself {
							// its attributes alone
							true => {
								out.extend(prefixed("+", now));
								out.extend(prefixed(" ", itself));
							}
							false => {
								out.extend(prefixed("-", was));
								out.extend(prefixed("+", now));
								out.extend(prefixed("+", itself));
							}
						}
					}
					// its docs alone
					(DiffStatus::Changed, _) => {
						let itself = now.split_off(now.len() - 1);
						out.extend(prefixed("+", now));
						out.extend(prefixed(" ", itself));
					}
					_ => out.extend(prefixed(
						"-",
						Self::member(&member.symbol, false),
					)),
				}
			}
			out.push("  }".into());
		}
		out.push("```".into());
		out
	}

	/// The signature of a symbol, a line a param where it is long.
	fn declared(symbol: &PlacedSymbol) -> Vec<String> {
		Self::layout(&symbol.signature())
	}

	/// A field or variant as its type holds it, after the first sentence of
	/// its docs.
	fn member(member: &PlacedSymbol, with_doc: bool) -> Vec<String> {
		let mut lines = Vec::<String>::new();
		if with_doc {
			for word in member.symbol.summary().split_whitespace() {
				match lines.last_mut() {
					Some(line)
						if line.chars().count() + word.chars().count()
							< Self::WIDTH - 8 =>
					{
						line.push(' ');
						line.push_str(word);
					}
					_ => lines.push(word.to_string()),
				}
			}
		}
		lines
			.into_iter()
			.map(|line| format!("    /// {line}"))
			.chain([format!("    {},", member.symbol.signature)])
			.collect()
	}

	/// `signature` on one line, or with a line a param where that is too wide.
	fn layout(signature: &str) -> Vec<String> {
		let whole = || vec![signature.to_string()];
		let Some(open) = signature.find('(') else {
			return whole();
		};
		if signature.chars().count() <= Self::WIDTH {
			return whole();
		}
		let (mut params, mut start) = (Vec::new(), open + 1);
		// brackets open, and generics inside the params
		let (mut depth, mut generics) = (0, 0);
		let mut last = ' ';
		for (index, letter) in signature
			.char_indices()
			.skip_while(|(index, _)| *index < open)
		{
			match letter {
				'(' | '[' | '{' => depth += 1,
				')' | ']' | '}' => {
					depth -= 1;
					if depth == 0 {
						let param = signature[start..index].trim();
						if params.is_empty() {
							return whole();
						}
						if !param.is_empty() {
							params.push(param);
						}
						return [signature[..=open].to_string()]
							.into_iter()
							.chain(
								params
									.iter()
									.map(|param| format!("    {param},")),
							)
							.chain([signature[index..].to_string()])
							.collect();
					}
				}
				'<' => generics += 1,
				// an arrow closes nothing
				'>' if last != '-' && last != '=' => {
					generics = (generics - 1).max(0)
				}
				',' if depth == 1 && generics == 0 => {
					params.push(signature[start..index].trim());
					start = index + 1;
				}
				_ => {}
			}
			last = letter;
		}
		whole()
	}
}

/// `lines` under `heading`, nothing where there are none.
fn section(heading: &str, lines: Vec<String>) -> Vec<String> {
	if lines.is_empty() {
		return lines;
	}
	[heading.to_string(), String::new()]
		.into_iter()
		.chain(lines)
		.chain([String::new()])
		.collect()
}

/// What `symbol` derives, the attributes that say what a type is.
fn derives(symbol: &PlacedSymbol) -> Vec<String> {
	symbol
		.symbol
		.attributes
		.iter()
		.filter(|attribute| attribute.starts_with("#[derive("))
		.map(SmolStr::to_string)
		.collect()
}

/// The attributes `before` has and `after` does not, then those `after` alone
/// has.
fn attribute_changes(
	before: &PlacedSymbol,
	after: &PlacedSymbol,
) -> (Vec<String>, Vec<String>) {
	let only = |of: &PlacedSymbol, other: &PlacedSymbol| {
		of.symbol
			.attributes
			.iter()
			.filter(|attribute| !other.symbol.attributes.contains(attribute))
			.map(SmolStr::to_string)
			.collect::<Vec<_>>()
	};
	(only(before, after), only(after, before))
}

/// Whether `symbol` only names what is elsewhere, so its signature is all
/// there is to it.
fn is_declaration(symbol: &PlacedSymbol) -> bool {
	matches!(
		symbol.symbol.kind,
		SymbolKind::Module | SymbolKind::Reexport
	)
}

/// The word its language declares `symbol` with, ie `trait`.
fn keyword(symbol: &PlacedSymbol) -> &str {
	match (symbol.symbol.kind, symbol.symbol.around_name()) {
		(SymbolKind::Macro, _) => "macro",
		(SymbolKind::Implementation, _) => "impl",
		(_, Some((before, _))) => before
			.split_whitespace()
			.rfind(|word| *word != "mut")
			.unwrap_or_default(),
		_ => "",
	}
}

fn mark(status: DiffStatus) -> &'static str {
	match status {
		DiffStatus::Added => "+",
		DiffStatus::Removed => "-",
		DiffStatus::Changed => "~",
		DiffStatus::Moved | DiffStatus::Renamed => ">",
	}
}

fn word(status: DiffStatus) -> &'static str {
	match status {
		DiffStatus::Added => "added",
		DiffStatus::Removed => "removed",
		DiffStatus::Changed => "changed",
		DiffStatus::Moved => "moved",
		DiffStatus::Renamed => "renamed",
	}
}

/// The lines `file` gained and lost, empty where it only moved.
fn line_counts(file: &FileDiff) -> String {
	match (file.gained, file.lost) {
		(0, 0) => String::new(),
		(gained, lost) => format!(" (+{gained} -{lost})"),
	}
}

fn bodies(count: usize) -> Option<String> {
	match count {
		0 => None,
		1 => Some("1 body changed".into()),
		count => Some(format!("{count} bodies changed")),
	}
}

fn counted(count: usize, noun: &str) -> String {
	match count {
		1 => format!("1 {noun}"),
		count => format!("{count} {noun}s"),
	}
}

/// `note` opening with a capital.
fn sentence(note: &str) -> String {
	let mut letters = note.chars();
	letters
		.next()
		.map(|first| first.to_uppercase().chain(letters).collect())
		.unwrap_or_default()
}

/// Opens a block on the last of `lines`.
fn open_brace(lines: &mut [String]) {
	if let Some(last) = lines.last_mut() {
		last.push_str(" {");
	}
}
