//! [`OutlineDiff`], what a change did to the symbols of the documents it
//! touched.
//!
//! ```mermaid
//! flowchart TD
//!     changes["DocumentChange, each document's outline either side"] --> same["same kind and path in one document"]
//!     same -->|left over| moved["same name in another module"]
//!     moved -->|left over| renamed["same body under another name"]
//!     renamed -->|left over| pools["added, or removed"]
//!     same & moved & renamed --> compared["compared: signature, docs, members, body"]
//!     pools & compared --> modules["ModuleDiff, by module"]
//! ```
use super::rust_parser::one_line;
use crate::prelude::*;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;

/// A source document read for an [`OutlineDiff`].
#[derive(Debug, Clone)]
pub struct OutlinedDocument {
	/// The module it is, ie `beet_core::utils::diff_ext`.
	pub module: SmolStr,
	/// Its path, as a link to it is written.
	pub path: SmolStr,
	/// Its text, which its outline's positions are of.
	pub source: String,
	/// The conditions it is built under, outermost first, which only what
	/// declares it says.
	pub cfg: Vec<SmolStr>,
	/// Whether it is built for tests alone, as [`Self::cfg`].
	pub among_tests: bool,
	/// Its symbols.
	pub outline: SymbolOutline,
}

/// A source document a change touched: added where it was not there before,
/// removed where it is not after, and renamed where its path differs.
#[derive(Debug, Clone)]
pub struct DocumentChange {
	/// The document as it was.
	pub before: Option<OutlinedDocument>,
	/// The document as it is.
	pub after: Option<OutlinedDocument>,
}

/// What a change did to the symbols of the documents it touched, as data: a
/// symbol is one added, removed, moved, renamed or changed, told by its kind,
/// its path and the conditions it is built under, then by what it holds. What
/// a type holds follows it wherever it goes.
#[derive(Debug, Default, Clone, Serialize)]
pub struct OutlineDiff {
	/// Each module touched, by name.
	pub modules: Vec<ModuleDiff>,
}

/// What a change did to one module.
#[derive(Debug, Default, Clone, Serialize)]
pub struct ModuleDiff {
	/// Its name.
	pub name: SmolStr,
	/// The document it is, `None` where that did not change under this name
	/// and only symbols left it.
	pub path: Option<SmolStr>,
	/// What happened to the document.
	pub status: ModuleStatus,
	/// The first sentence of its docs, where it is new.
	pub summary: String,
	/// Whether part of it could not be read.
	pub has_errors: bool,
	/// Its symbols added, removed, moved, renamed or changed in more than
	/// their body.
	pub symbols: Vec<SymbolDiff>,
	/// Its symbols whose body changed.
	pub bodies: Vec<BodyDiff>,
	/// Its symbols whose docs alone changed, past the first sentence.
	pub docs: Vec<PlacedSymbol>,
	/// The traits its types implement now, or no longer.
	pub implementations: Vec<SymbolDiff>,
	/// Its tests by name, added, removed or changed.
	pub tests: Vec<(DiffStatus, SmolStr)>,
	/// How many symbols built for tests alone changed that are no test, ie a
	/// fixture or the `mod test` itself.
	pub test_symbols: usize,
}

/// What happened to a module's document.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub enum ModuleStatus {
	/// It stayed where it was.
	#[default]
	Kept,
	/// It is new.
	Added,
	/// It is gone.
	Removed,
	/// It has another path, and another name where its module's differs.
	Renamed {
		/// The path it had.
		path: SmolStr,
		/// The module it was.
		module: SmolStr,
	},
}

/// What happened to a symbol.
#[derive(
	Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize,
)]
pub enum DiffStatus {
	/// It is new.
	Added,
	/// It is in another module.
	Moved,
	/// It has another name.
	Renamed,
	/// It is written otherwise.
	Changed,
	/// It is gone.
	Removed,
}

/// One symbol a change touched.
#[derive(Debug, Clone, Serialize)]
pub struct SymbolDiff {
	/// What happened to it.
	pub status: DiffStatus,
	/// It as it is, or as it was where it is gone.
	pub symbol: PlacedSymbol,
	/// It as it was, `None` where it is new or gone.
	pub before: Option<Box<PlacedSymbol>>,
	/// Whether its signature or its attributes changed, a new name aside.
	pub reshaped: bool,
	/// What happened to its docs.
	pub doc: Option<DocChange>,
	/// Its fields or variants added, removed or changed.
	pub members: Vec<SymbolDiff>,
}

/// What happened to the docs of a symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum DocChange {
	/// It had none.
	Added,
	/// Its first sentence says something else.
	Reworded,
	/// What follows its first sentence does.
	Edited,
}

/// The lines a symbol's body gained and lost.
#[derive(Debug, Clone, Serialize)]
pub struct BodyDiff {
	/// The symbol.
	pub symbol: PlacedSymbol,
	/// How many lines are new.
	pub gained: usize,
	/// How many are gone.
	pub lost: usize,
}

/// A [`Symbol`] and where it is.
#[derive(Debug, Clone, Serialize)]
pub struct PlacedSymbol {
	/// The symbol, the body of a trait's implementation held whole.
	pub symbol: Symbol,
	/// The module its document is.
	pub module: SmolStr,
	/// The document holding it, by its path after the change where it is still
	/// there.
	pub path: SmolStr,
	/// The line it is on, from one. Where it is gone from a document still
	/// there, the line now where it was.
	pub line: u32,
	/// The modules holding it inside its document, outermost first.
	pub scope: Vec<SmolStr>,
	/// The type or trait holding it, its generics left out, empty where none
	/// does.
	pub container: SmolStr,
	/// Whether `container` is a type its own document keeps private.
	pub container_private: bool,
	/// Its fields or variants.
	pub members: Vec<PlacedSymbol>,
}

impl PlacedSymbol {
	/// Whether it is of the kind and name of `other`, and where `by_condition`
	/// built under the same conditions.
	fn is_named_as(&self, other: &Self, by_condition: bool) -> bool {
		self.symbol.kind == other.symbol.kind
			&& self.symbol.name == other.symbol.name
			&& (!by_condition || self.symbol.cfg == other.symbol.cfg)
	}

	/// Its name after those of what holds it in its document, ie
	/// `Till::open`.
	pub fn name(&self) -> String {
		self.scope
			.iter()
			.chain((!self.container.is_empty()).then_some(&self.container))
			.chain([&self.symbol.name])
			.map(SmolStr::as_str)
			.collect::<Vec<_>>()
			.join("::")
	}

	/// Its signature, the type holding it before its name, ie
	/// `pub fn Till::open(&self)`.
	pub fn signature(&self) -> String {
		match (self.container.is_empty(), self.symbol.around_name()) {
			(false, Some((before, after))) => {
				format!(
					"{before}{}::{}{after}",
					self.container, self.symbol.name
				)
			}
			_ => self.symbol.signature.to_string(),
		}
	}

	/// Whether it is given out, a trait's implementation wherever both are.
	pub fn is_public(&self) -> bool {
		self.symbol.public || self.symbol.implements().is_some()
	}

	/// Its signature with its own name masked, which a rename leaves alone.
	fn shape(&self) -> String {
		match (self.symbol.kind, self.symbol.around_name()) {
			// what these are called is all they say
			(
				SymbolKind::Implementation
				| SymbolKind::Reexport
				| SymbolKind::Field
				| SymbolKind::EnumMember,
				_,
			)
			| (_, None) => self.symbol.signature.to_string(),
			(_, Some((before, after))) => format!("{before}§{after}"),
		}
	}

	/// Whether it is a type or a trait, whose items follow it.
	fn is_type(&self) -> bool {
		matches!(
			self.symbol.kind,
			SymbolKind::Struct | SymbolKind::Enum | SymbolKind::Interface
		)
	}

	/// Whether it may be told by its name or body once it leaves its module,
	/// as what only names another symbol may not.
	fn is_followed(&self) -> bool {
		!matches!(
			self.symbol.kind,
			SymbolKind::Module
				| SymbolKind::Reexport
				| SymbolKind::Implementation
		)
	}

	/// Whether it and `other` are written the same, wherever they are.
	fn is_same(&self, other: &Self) -> bool {
		self.shape() == other.shape()
			&& self.symbol.doc == other.symbol.doc
			&& self.symbol.attributes == other.symbol.attributes
			&& one_line(&self.symbol.body) == one_line(&other.symbol.body)
			&& self.members.len() == other.members.len()
			&& self
				.members
				.iter()
				.zip(&other.members)
				.all(|(member, other)| {
					member.symbol.name == other.symbol.name
						&& member.is_same(other)
				})
	}

	/// Whether it has the attributes of `other` and no more, in any order.
	fn has_attributes_of(&self, other: &Self) -> bool {
		let (own, others) = (&self.symbol.attributes, &other.symbol.attributes);
		own.len() == others.len()
			&& own.iter().all(|attribute| others.contains(attribute))
	}

	/// The words of what it holds, its own name masked.
	fn masked_words(&self) -> Vec<&str> {
		words(&self.symbol.body)
			.chain(
				self.members
					.iter()
					.flat_map(|member| words(&member.symbol.signature)),
			)
			.map(|word| match word == self.symbol.name {
				true => "§",
				false => word,
			})
			.collect()
	}
}

impl OutlineDiff {
	/// What `changes` did to the symbols of the documents they touched.
	pub fn new(changes: Vec<DocumentChange>) -> Self {
		let mut diff = Differ::default();
		for change in changes {
			diff.read(change);
		}
		for pair in [Differ::pair_moves, Differ::pair_renames] {
			// types first, what they hold following them
			for types_only in [true, false] {
				pair(&mut diff, types_only);
				diff.follow_types();
			}
		}
		diff.finish()
	}
}

/// An [`OutlineDiff`] being told: the symbols either side, and which are not
/// yet paired.
#[derive(Default)]
struct Differ {
	modules: BTreeMap<SmolStr, ModuleDiff>,
	before: Vec<PlacedSymbol>,
	after: Vec<PlacedSymbol>,
	/// The unpaired of `before`, by index.
	removed: Vec<usize>,
	/// The unpaired of `after`, by index.
	added: Vec<usize>,
	pairs: Vec<Pair>,
}

/// One symbol either side, by index.
#[derive(Clone, Copy)]
struct Pair {
	before: usize,
	after: usize,
	how: Pairing,
}

/// How a [`Pair`] was told.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pairing {
	/// By its path in one document.
	Kept,
	/// By its name in another module.
	Moved,
	/// By what it holds, under another name.
	Renamed,
	/// By the type holding it, which was itself moved or renamed.
	Followed,
}

impl Differ {
	/// The least two symbols of one name in two modules share to be one.
	const MOVED: f32 = 0.5;
	/// The least two bodies under two names share to be one symbol, in one
	/// document.
	const RENAMED_NEAR: f32 = 0.8;
	/// [`Self::RENAMED_NEAR`] between two documents.
	const RENAMED_FAR: f32 = 0.9;
	/// The fewest words that tell a body from any other.
	const TELLING_WORDS: usize = 12;
	/// The least the docs of two symbols too short to tell share to be one.
	const RENAMED_DOC: f32 = 0.6;

	fn module(&mut self, name: &SmolStr) -> &mut ModuleDiff {
		self.modules
			.entry(name.clone())
			.or_insert_with(|| ModuleDiff {
				name: name.clone(),
				..default()
			})
	}

	/// Reads one document's change, pairing what kept its place.
	fn read(&mut self, change: DocumentChange) {
		let DocumentChange { before, after } = change;
		let Some(document) = after.as_ref().or(before.as_ref()) else {
			return;
		};
		// the document's own module
		let status = match (&before, &after) {
			(None, _) => ModuleStatus::Added,
			(_, None) => ModuleStatus::Removed,
			(Some(before), Some(after)) if before.path != after.path => {
				ModuleStatus::Renamed {
					path: before.path.clone(),
					module: before.module.clone(),
				}
			}
			_ => ModuleStatus::Kept,
		};
		let module_name = document.module.clone();
		let module = self.module(&module_name);
		module.path = Some(document.path.clone());
		module.has_errors =
			after.as_ref().is_some_and(|after| after.outline.has_errors);
		if status == ModuleStatus::Added {
			module.summary = document.outline.root.symbol.summary();
		}
		module.status = status;
		// what is gone is found where it was in the document as it is
		let sources =
			before.as_ref().zip(after.as_ref()).map(|(before, after)| {
				(
					before.source.clone(),
					after.source.clone(),
					after.path.clone(),
				)
			});
		// its symbols either side, its tests told apart
		let [before, after] = [before, after].map(|document| {
			document
				.map(Placing::symbols)
				.unwrap_or_default()
				.into_iter()
				.partition::<Vec<_>, _>(|symbol| symbol.symbol.among_tests)
		});
		module.read_tests(&before.0, &after.0);
		let (from, to) = (self.before.len(), self.after.len());
		self.before.extend(before.1);
		self.after.extend(after.1);
		let mut removed = (from..self.before.len()).collect::<Vec<_>>();
		let mut added = (to..self.after.len()).collect::<Vec<_>>();
		// a name declared once per target is told by its condition first
		for by_condition in [true, false] {
			removed.retain(|before| {
				let old = &self.before[*before];
				let Some(found) = added.iter().position(|after| {
					let new = &self.after[*after];
					new.is_named_as(old, by_condition)
						&& new.container == old.container
						&& new.scope == old.scope
				}) else {
					return true;
				};
				self.pairs.push(Pair {
					before: *before,
					after: added.remove(found),
					how: Pairing::Kept,
				});
				false
			});
		}
		if let Some((before, after, path)) = sources {
			for index in &removed {
				let symbol = &mut self.before[*index];
				symbol.path = path.clone();
				symbol.line =
					diff_ext::line_after(&before, &after, symbol.line as usize)
						as u32;
			}
		}
		self.removed.extend(removed);
		self.added.extend(added);
	}

	/// Pairs one name lost by a module and gained by another.
	fn pair_moves(&mut self, types_only: bool) {
		let is_named = |old: &PlacedSymbol, new: &PlacedSymbol| {
			old.symbol.kind == new.symbol.kind
				&& old.symbol.name == new.symbol.name
				&& old.container == new.container
		};
		let mut candidates = Vec::new();
		for before in self.unpaired(types_only) {
			let old = &self.before[before];
			let named = self
				.added
				.iter()
				.copied()
				.filter(|after| is_named(old, &self.after[*after]))
				.collect::<Vec<_>>();
			// lost once and gained once, it is one symbol however it was
			// written again
			let is_only = named.len() == 1
				&& self
					.removed
					.iter()
					.filter(|other| is_named(old, &self.before[**other]))
					.count() == 1;
			let old_shape = old.shape();
			let old_words = words(&old_shape)
				.chain(words(&old.symbol.body))
				.collect::<Vec<_>>();
			for after in named {
				let new = &self.after[after];
				let new_shape = new.shape();
				let new_words = words(&new_shape)
					.chain(words(&new.symbol.body))
					.collect::<Vec<_>>();
				let signatures = |symbol: &PlacedSymbol| {
					symbol
						.members
						.iter()
						.map(|member| member.symbol.signature.clone())
						.collect::<Vec<_>>()
				};
				let by_words =
					diff_ext::likeness(&old_words, &new_words, Self::MOVED);
				let by_members =
					match old.members.is_empty() || new.members.is_empty() {
						true => None,
						false => diff_ext::likeness(
							&signatures(old),
							&signatures(new),
							Self::MOVED,
						),
					};
				let score =
					[by_words, by_members, is_only.then_some(Self::MOVED)]
						.into_iter()
						.flatten()
						.reduce(f32::max);
				if let Some(score) = score {
					candidates.push((score, before, after));
				}
			}
		}
		self.pair_best(candidates, Pairing::Moved);
	}

	/// Pairs one body under two names.
	fn pair_renames(&mut self, types_only: bool) {
		let new_words = self
			.added
			.iter()
			.map(|after| (*after, self.after[*after].masked_words()))
			.collect::<Vec<_>>();
		let mut candidates = Vec::new();
		for before in self.unpaired(types_only) {
			let old = &self.before[before];
			let old_words = old.masked_words();
			for (after, new_words) in &new_words {
				let new = &self.after[*after];
				if old.symbol.kind != new.symbol.kind
					|| old.symbol.name == new.symbol.name
					|| old.container != new.container
				{
					continue;
				}
				let score =
					Self::rename_likeness((old, &old_words), (new, new_words));
				if let Some(score) = score {
					candidates.push((score, before, *after));
				}
			}
		}
		self.pair_best(candidates, Pairing::Renamed);
	}

	/// How alike two symbols of two names are, `None` where they are two.
	fn rename_likeness(
		(old, old_words): (&PlacedSymbol, &[&str]),
		(new, new_words): (&PlacedSymbol, &[&str]),
	) -> Option<f32> {
		let is_near = old.path == new.path || old.module == new.module;
		if old_words.len().min(new_words.len()) >= Self::TELLING_WORDS {
			let floor = match is_near {
				true => Self::RENAMED_NEAR,
				false => Self::RENAMED_FAR,
			};
			return diff_ext::likeness(old_words, new_words, floor);
		}
		// too little to tell by: the same shape and docs in one module
		if !is_near || old_words != new_words || old.shape() != new.shape() {
			return None;
		}
		match old.symbol.doc.is_empty() && new.symbol.doc.is_empty() {
			true => Some(Self::MOVED),
			false => diff_ext::likeness(
				&words(&old.symbol.doc).collect::<Vec<_>>(),
				&words(&new.symbol.doc).collect::<Vec<_>>(),
				Self::RENAMED_DOC,
			),
		}
	}

	/// Pairs what a type held with what it holds under its new place.
	fn follow_types(&mut self) {
		type Place = (SmolStr, Vec<SmolStr>, SmolStr);
		let place = |symbol: &PlacedSymbol, name: &SmolStr| -> Place {
			(symbol.module.clone(), symbol.scope.clone(), name.clone())
		};
		let types = self
			.pairs
			.iter()
			.filter(|pair| pair.how != Pairing::Kept)
			.map(|pair| (&self.before[pair.before], &self.after[pair.after]))
			.filter(|(old, _)| old.is_type())
			.map(|(old, new)| {
				(place(old, &old.symbol.name), place(new, &new.symbol.name))
			})
			.collect::<HashMap<_, _>>();
		for before in self.removed.clone() {
			let old = &self.before[before];
			let Some(target) = types.get(&place(old, &old.container)) else {
				continue;
			};
			let found = [true, false].into_iter().find_map(|by_condition| {
				self.added.iter().copied().find(|after| {
					let new = &self.after[*after];
					new.is_named_as(old, by_condition)
						&& place(new, &new.container) == *target
				})
			});
			if let Some(after) = found {
				self.pair(before, after, Pairing::Followed);
			}
		}
	}

	/// The symbols lost that may be told once they leave their module.
	fn unpaired(&self, types_only: bool) -> Vec<usize> {
		self.removed
			.iter()
			.copied()
			.filter(|before| {
				let old = &self.before[*before];
				old.is_followed() && (!types_only || old.is_type())
			})
			.collect()
	}

	/// Pairs `candidates` the likest first, each symbol once.
	fn pair_best(
		&mut self,
		mut candidates: Vec<(f32, usize, usize)>,
		how: Pairing,
	) {
		candidates.sort_by(|first, second| second.0.total_cmp(&first.0));
		for (_, before, after) in candidates {
			if self.removed.contains(&before) && self.added.contains(&after) {
				self.pair(before, after, how);
			}
		}
	}

	fn pair(&mut self, before: usize, after: usize, how: Pairing) {
		self.removed.retain(|other| *other != before);
		self.added.retain(|other| *other != after);
		self.pairs.push(Pair { before, after, how });
	}

	/// Writes every pair compared and every symbol left over.
	fn finish(mut self) -> OutlineDiff {
		for Pair { before, after, how } in core::mem::take(&mut self.pairs) {
			let (old, new) =
				(self.before[before].clone(), self.after[after].clone());
			self.module(&new.module.clone()).compare(old, new, how);
		}
		let left_over = core::mem::take(&mut self.added)
			.into_iter()
			.map(|after| (DiffStatus::Added, self.after[after].clone()))
			.chain(core::mem::take(&mut self.removed).into_iter().map(
				|before| (DiffStatus::Removed, self.before[before].clone()),
			))
			.collect::<Vec<_>>();
		for (status, symbol) in left_over {
			if self.is_declaration_of_change(&symbol) {
				continue;
			}
			let is_implementation = symbol.symbol.implements().is_some();
			// what a renamed document lost is told under its new name
			let module = self
				.modules
				.values()
				.find(|module| module.path.as_ref() == Some(&symbol.path))
				.map(|module| module.name.clone())
				.unwrap_or_else(|| symbol.module.clone());
			let module = self.module(&module);
			let diff = SymbolDiff::new(status, symbol);
			match is_implementation {
				true => module.implementations.push(diff),
				false => module.symbols.push(diff),
			}
		}
		OutlineDiff {
			modules: self.modules.into_values().collect(),
		}
	}

	/// Whether `symbol` only declares or gives out a module added or removed,
	/// which that module says itself.
	fn is_declaration_of_change(&self, symbol: &PlacedSymbol) -> bool {
		let name = symbol.symbol.name.as_str();
		let child = match symbol.symbol.kind {
			SymbolKind::Module => name,
			SymbolKind::Reexport => match name
				.strip_prefix("self::")
				.unwrap_or(name)
				.strip_suffix("::*")
			{
				Some(child) if !child.contains("::") => child,
				_ => return false,
			},
			_ => return false,
		};
		let declared = [symbol.module.as_str()]
			.into_iter()
			.chain(symbol.scope.iter().map(SmolStr::as_str))
			.chain([child])
			.collect::<Vec<_>>()
			.join("::");
		self.modules.get(declared.as_str()).is_some_and(|module| {
			matches!(module.status, ModuleStatus::Added | ModuleStatus::Removed)
		})
	}
}

impl ModuleDiff {
	/// Reads the tests either side, by name.
	fn read_tests(&mut self, before: &[PlacedSymbol], after: &[PlacedSymbol]) {
		let find = |symbols: &[PlacedSymbol], symbol: &PlacedSymbol| {
			symbols
				.iter()
				.find(|other| {
					other.symbol.kind == symbol.symbol.kind
						&& other.symbol.runs_as_test
							== symbol.symbol.runs_as_test
						&& other.name() == symbol.name()
				})
				.cloned()
		};
		let changes = after
			.iter()
			.filter_map(|new| match find(before, new) {
				None => Some((DiffStatus::Added, new)),
				Some(old) if !old.is_same(new) => {
					Some((DiffStatus::Changed, new))
				}
				Some(_) => None,
			})
			.chain(
				before
					.iter()
					.filter(|old| find(after, old).is_none())
					.map(|old| (DiffStatus::Removed, old)),
			);
		for (status, symbol) in changes {
			match symbol.symbol.runs_as_test {
				true => self.tests.push((status, symbol.symbol.name.clone())),
				false => self.test_symbols += 1,
			}
		}
	}

	/// Writes what changed between one symbol either side.
	fn compare(&mut self, old: PlacedSymbol, new: PlacedSymbol, how: Pairing) {
		// under a new name of its own or of its type, the rest is compared
		let is_reshaped = match how {
			Pairing::Followed | Pairing::Renamed => old.shape() != new.shape(),
			Pairing::Kept | Pairing::Moved => {
				old.symbol.signature != new.symbol.signature
			}
		} || !old.has_attributes_of(&new);
		// a body that only calls itself by its new name is unchanged
		let unnamed = |symbol: &PlacedSymbol| {
			words(&symbol.symbol.body)
				.filter(|word| *word != symbol.symbol.name)
				.map(str::to_string)
				.collect::<Vec<_>>()
		};
		let is_body_changed = one_line(&old.symbol.body)
			!= one_line(&new.symbol.body)
			&& (how != Pairing::Renamed || unnamed(&old) != unnamed(&new));
		if is_body_changed {
			let (gained, lost) =
				diff_ext::line_counts(&old.symbol.body, &new.symbol.body);
			self.bodies.push(BodyDiff {
				symbol: new.clone(),
				gained,
				lost,
			});
		}
		let status = match how {
			Pairing::Moved => DiffStatus::Moved,
			Pairing::Renamed => DiffStatus::Renamed,
			Pairing::Kept | Pairing::Followed => DiffStatus::Changed,
		};
		let diff = SymbolDiff {
			reshaped: is_reshaped,
			doc: DocChange::between(&old.symbol, &new.symbol),
			members: SymbolDiff::members(&old, &new),
			before: Some(Box::new(old)),
			..SymbolDiff::new(status, new)
		};
		let is_shown = status != DiffStatus::Changed
			|| diff.reshaped
			|| !diff.members.is_empty();
		match (is_shown, diff.doc) {
			(false, None) => {}
			(false, Some(DocChange::Edited)) => self.docs.push(diff.symbol),
			_ => self.symbols.push(diff),
		}
	}
}

impl SymbolDiff {
	fn new(status: DiffStatus, symbol: PlacedSymbol) -> Self {
		Self {
			status,
			symbol,
			before: None,
			reshaped: false,
			doc: None,
			members: default(),
		}
	}

	/// The fields or variants of a type that changed, by name, those gone
	/// last.
	fn members(old: &PlacedSymbol, new: &PlacedSymbol) -> Vec<Self> {
		let find = |symbol: &PlacedSymbol, name: &SmolStr| {
			symbol
				.members
				.iter()
				.find(|member| member.symbol.name == *name)
				.cloned()
		};
		new.members
			.iter()
			.filter_map(|member| match find(old, &member.symbol.name) {
				None => Self::new(DiffStatus::Added, member.clone()).xsome(),
				Some(before) => {
					let reshaped = before.symbol.signature
						!= member.symbol.signature
						|| !before.has_attributes_of(member);
					let doc =
						DocChange::between(&before.symbol, &member.symbol)
							.filter(|change| *change != DocChange::Edited);
					(reshaped || doc.is_some()).then(|| Self {
						reshaped,
						doc,
						before: Some(Box::new(before)),
						..Self::new(DiffStatus::Changed, member.clone())
					})
				}
			})
			.chain(
				old.members
					.iter()
					.filter(|member| find(new, &member.symbol.name).is_none())
					.map(|member| {
						Self::new(DiffStatus::Removed, member.clone())
					}),
			)
			.collect()
	}
}

impl DocChange {
	/// What happened to the docs of `old`, now `new`, `None` where they say
	/// the same.
	fn between(old: &Symbol, new: &Symbol) -> Option<Self> {
		if old.doc == new.doc {
			return None;
		}
		let before = old.summary();
		match before == new.summary() {
			true => Self::Edited,
			false if before.is_empty() => Self::Added,
			false => Self::Reworded,
		}
		.xsome()
	}
}

/// The symbols of one document being placed, in the order it writes them.
struct Placing {
	module: SmolStr,
	path: SmolStr,
	source: String,
	/// What every symbol is built under.
	cfg: Vec<SmolStr>,
	/// Whether every symbol is a test's.
	among_tests: bool,
	/// Where each line starts.
	lines: Vec<u32>,
	symbols: Vec<PlacedSymbol>,
}

impl Placing {
	fn symbols(document: OutlinedDocument) -> Vec<PlacedSymbol> {
		let lines = document
			.source
			.match_indices('\n')
			.map(|(index, _)| index as u32 + 1)
			.collect();
		let mut placing = Self {
			module: document.module,
			path: document.path,
			source: document.source,
			cfg: document.cfg,
			among_tests: document.among_tests,
			lines,
			symbols: default(),
		};
		placing.items(&[], &SmolStr::default(), document.outline.root.members);
		placing.mark_containers();
		placing.symbols
	}

	/// Says which symbols a private type of this document holds.
	fn mark_containers(&mut self) {
		let private = self
			.symbols
			.iter()
			.filter(|symbol| symbol.is_type() && !symbol.symbol.public)
			.map(|symbol| (symbol.scope.clone(), symbol.symbol.name.clone()))
			.collect::<Vec<_>>();
		for symbol in &mut self.symbols {
			symbol.container_private = private.iter().any(|(scope, name)| {
				*scope == symbol.scope && *name == symbol.container
			});
		}
	}

	/// Places `items`, held by the modules `scope` and the type `container`.
	fn items(
		&mut self,
		scope: &[SmolStr],
		container: &SmolStr,
		items: Vec<OutlinedSymbol>,
	) {
		for mut item in items {
			let members = core::mem::take(&mut item.members);
			let name = item.symbol.name.clone();
			match item.symbol.kind {
				SymbolKind::Module => {
					self.place(scope, container, item);
					let inner = [scope, &[name]].concat();
					self.items(&inner, &default(), members);
				}
				SymbolKind::Interface => {
					self.place(scope, container, item);
					self.items(scope, &name, members);
				}
				SymbolKind::Implementation
					if item.symbol.implements().is_some() =>
				{
					// a trait says what it holds, so it is one symbol
					if let Some(body) = &item.body {
						item.symbol.body = self.source
							[body.start as usize..body.end as usize]
							.to_string();
					}
					self.place(scope, container, item);
				}
				// a type's own lends the type's name to what it holds
				SymbolKind::Implementation => {
					let owner = match name.ends_with('>') {
						true => name.split('<').next().unwrap_or(&name).into(),
						false => name,
					};
					self.items(scope, &owner, members);
				}
				_ => {
					let among_tests = item.symbol.among_tests;
					let members = members
						.into_iter()
						.filter(|member| {
							member.symbol.among_tests == among_tests
						})
						.map(|member| self.placed(&[], &default(), member))
						.collect();
					self.place(scope, container, item);
					if let Some(placed) = self.symbols.last_mut() {
						placed.members = members;
					}
				}
			}
		}
	}

	fn place(
		&mut self,
		scope: &[SmolStr],
		container: &SmolStr,
		item: OutlinedSymbol,
	) {
		let placed = self.placed(scope, container, item);
		self.symbols.push(placed);
	}

	fn placed(
		&self,
		scope: &[SmolStr],
		container: &SmolStr,
		mut item: OutlinedSymbol,
	) -> PlacedSymbol {
		item.symbol.among_tests |= self.among_tests;
		item.symbol.cfg.splice(0..0, self.cfg.iter().cloned());
		PlacedSymbol {
			symbol: item.symbol,
			module: self.module.clone(),
			path: self.path.clone(),
			line: self.lines.partition_point(|line| *line <= item.span.start)
				as u32 + 1,
			scope: scope.to_vec(),
			container: container.clone(),
			container_private: false,
			members: default(),
		}
	}
}

/// The words of `text` and each mark between them.
fn words(text: &str) -> impl Iterator<Item = &str> {
	let is_word = |letter: char| letter.is_alphanumeric() || letter == '_';
	let mut rest = text;
	core::iter::from_fn(move || {
		rest = rest.trim_start();
		let first = rest.chars().next()?;
		let end = match is_word(first) {
			true => rest
				.find(|letter: char| !is_word(letter))
				.unwrap_or(rest.len()),
			false => first.len_utf8(),
		};
		let (word, after) = rest.split_at(end);
		rest = after;
		Some(word)
	})
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn document(module: &str, source: &str) -> OutlinedDocument {
		OutlinedDocument {
			module: module.into(),
			path: format!("src/{module}.rs").into(),
			source: source.into(),
			cfg: default(),
			among_tests: false,
			outline: RustParser::outline(source),
		}
	}

	/// The documents of two sides by module, a side empty where it is not
	/// there.
	fn diff(documents: &[(&str, &str, &str)]) -> OutlineDiff {
		let side = |module: &str, source: &str| {
			(!source.is_empty()).then(|| document(module, source))
		};
		documents
			.iter()
			.map(|(module, before, after)| DocumentChange {
				before: side(module, before),
				after: side(module, after),
			})
			.collect::<Vec<_>>()
			.xmap(OutlineDiff::new)
	}

	/// Every symbol told, by module, what happened and what it was called.
	fn told(diff: &OutlineDiff) -> Vec<String> {
		diff.modules
			.iter()
			.flat_map(|module| {
				module.symbols.iter().map(|entry| {
					let was = entry
						.before
						.as_ref()
						.map(|was| {
							format!(" from {}::{}", was.module, was.name())
						})
						.unwrap_or_default();
					format!(
						"{:?} {}::{}{was}",
						entry.status,
						module.name,
						entry.symbol.name()
					)
				})
			})
			.collect()
	}

	/// A body long enough to be told from any other.
	const BODY: &str = "{ let total = self.items.iter().map(|item| item.price).sum::<u32>(); total * 2 }";

	#[beet_core::test]
	fn tells_what_was_added_changed_and_removed() {
		let diff = diff(&[(
			"till",
			"/// Rings.\npub fn ring(count: u32) { beep() }
			pub fn close() { lock() }
			fn quiet() { hush() }",
			"/// Rings.\npub fn ring(count: u64) { beep() }
			pub struct Drawer { pub coins: u32 }
			fn quiet() { hush(); hush() }",
		)]);
		told(&diff).xpect_eq(vec![
			"Changed till::ring from till::ring".to_string(),
			"Added till::Drawer".into(),
			"Removed till::close".into(),
		]);
		let bodies = &diff.modules[0].bodies;
		bodies.len().xpect_eq(1);
		bodies[0].symbol.name().xpect_eq("quiet");
		(bodies[0].gained, bodies[0].lost).xpect_eq((1, 1));
	}

	#[beet_core::test]
	fn a_type_takes_its_items_with_it() {
		let shop = format!(
			"pub struct Basket {{ items: Vec<Item>, owner: String }}
			impl Basket {{ pub fn total(&self) -> u32 {BODY} pub fn new() {{}} }}"
		);
		// moved, only the type is told
		diff(&[("shop", &shop, "//! Empty."), ("cart", "", &shop)])
			.xref()
			.xmap(told)
			.xpect_eq(vec!["Moved cart::Basket from shop::Basket".to_string()]);
		// renamed likewise, a method that changed told as itself
		let renamed = shop
			.replace("Basket", "Trolley")
			.replace("fn new()", "fn new(owner: String)");
		diff(&[("shop", &shop, &renamed)])
			.xref()
			.xmap(told)
			.xpect_eq(vec![
				"Renamed shop::Trolley from shop::Basket".to_string(),
				"Changed shop::Trolley::new from shop::Basket::new".into(),
			]);
	}

	#[beet_core::test]
	fn a_rename_is_told_by_its_body() {
		let before = format!("impl Basket {{ fn total(&self) -> u32 {BODY} }}");
		let after = before.replace("fn total", "fn price");
		let diff = diff(&[("shop", &before, &after)]);
		told(&diff).xpect_eq(vec![
			"Renamed shop::Basket::price from shop::Basket::total".to_string(),
		]);
		diff.modules[0].symbols[0].reshaped.xpect_false();
		diff.modules[0].bodies.is_empty().xpect_true();
	}

	#[beet_core::test]
	fn a_name_per_target_is_told_by_its_condition() {
		let source = |unix: &str| {
			format!(
				"#[cfg(windows)] fn open() -> u8 {{ 1 }}
				#[cfg(unix)] fn open() -> {unix} {{ 2 }}"
			)
		};
		// the unix one alone, wherever it is written
		let after = source("u32").lines().rev().collect::<Vec<_>>().join("\n");
		let diff = diff(&[("os", &source("u16"), &after)]);
		diff.modules[0].symbols.len().xpect_eq(1);
		let entry = &diff.modules[0].symbols[0];
		entry
			.symbol
			.symbol
			.cfg
			.xpect_eq(vec![SmolStr::from("unix")]);
		entry
			.before
			.as_ref()
			.unwrap()
			.signature()
			.xpect_eq("fn open() -> u16");
	}

	#[beet_core::test]
	fn tests_are_told_apart() {
		let diff = diff(&[(
			"till",
			"struct Till { coins: u32 }
			#[cfg(test)] mod test { fn till() {} #[test] fn rings() {} }",
			"struct Till { coins: u32, #[cfg(test)] rung: bool }
			#[cfg(test)] mod test { fn till(open: bool) {} #[test] fn shuts() {} }",
		)]);
		let till = &diff.modules[0];
		told(&diff).is_empty().xpect_true();
		till.tests.xpect_eq(vec![
			(DiffStatus::Added, SmolStr::from("shuts")),
			(DiffStatus::Removed, "rings".into()),
		]);
		till.test_symbols.xpect_eq(1);
	}

	#[beet_core::test]
	fn members_and_docs_are_compared() {
		let diff = diff(&[(
			"shop",
			"/// Buys.\n/// More.\npub enum Till { Open, Shut }
			/// One. Two.\npub struct Doc;",
			"/// Sells.\npub enum Till { Open, Locked(u32) }
			/// One. Three.\npub struct Doc;",
		)]);
		let entry = &diff.modules[0].symbols[0];
		entry.doc.xpect_eq(Some(DocChange::Reworded));
		entry
			.members
			.iter()
			.map(|member| (member.status, member.symbol.name()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				(DiffStatus::Added, "Locked".to_string()),
				(DiffStatus::Removed, "Shut".into()),
			]);
		diff.modules[0].docs[0].name().xpect_eq("Doc");
	}

	/// REGRESSION: only what a type derives was compared, so a component
	/// requiring another was told as unchanged.
	#[beet_core::test]
	fn attributes_are_compared() {
		let diff = diff(&[(
			"till",
			"#[derive(Component)] #[require(Coins)] pub struct Till { #[param] open: bool }
			pub struct Drawer { #[param] coins: u32 }
			#[inline] #[must_use] fn ring() {}",
			"#[derive(Component)] #[require(Coins, Bell)] pub struct Till { #[param] open: bool }
			pub struct Drawer { #[param(short)] coins: u32 }
			#[must_use] #[inline] fn ring() {}",
		)]);
		told(&diff).xpect_eq(vec![
			"Changed till::Till from till::Till".to_string(),
			"Changed till::Drawer from till::Drawer".into(),
		]);
		let symbols = &diff.modules[0].symbols;
		symbols[0].reshaped.xpect_true();
		symbols[0].members.is_empty().xpect_true();
		symbols[1].reshaped.xpect_false();
		symbols[1].members[0].reshaped.xpect_true();
	}

	/// REGRESSION: a removed symbol was placed at its line in the document as
	/// it was, which in the document as it is holds something else.
	#[beet_core::test]
	fn a_removed_symbol_is_where_it_was() {
		let mut after =
			document("drawer", "// one\n// two\nfn open() {}\nfn shut() {}");
		after.path = "src/drawer.rs".into();
		let diff = OutlineDiff::new(vec![DocumentChange {
			before: Some(document(
				"till",
				"fn open() {}\nfn ring() {}\nfn shut() {}",
			)),
			after: Some(after),
		}]);
		diff.modules.len().xpect_eq(1);
		let ring = &diff.modules[0].symbols[0];
		ring.status.xpect_eq(DiffStatus::Removed);
		(ring.symbol.path.as_str(), ring.symbol.line)
			.xpect_eq(("src/drawer.rs", 4));
	}

	/// A document's symbols are built under what declares it.
	#[beet_core::test]
	fn a_document_hands_down_its_conditions() {
		let after = OutlinedDocument {
			cfg: vec!["unix".into()],
			..document("till", "#[cfg(feature = \"bell\")] pub fn ring() {}")
		};
		OutlineDiff::new(vec![DocumentChange {
			before: None,
			after: Some(after),
		}])
		.modules[0]
			.symbols[0]
			.symbol
			.symbol
			.cfg
			.xpect_eq(vec![SmolStr::from("unix"), "feature = \"bell\"".into()]);
	}

	#[beet_core::test]
	fn a_new_module_says_its_own_declaration() {
		let diff = diff(&[
			(
				"shop",
				"fn open() {}",
				"fn open() {} mod till; pub use till::*;",
			),
			("shop::till", "", "//! A till. It rings.\npub fn ring() {}"),
		]);
		told(&diff).xpect_eq(vec!["Added shop::till::ring".to_string()]);
		diff.modules[1].status.xpect_eq(ModuleStatus::Added);
		diff.modules[1].summary.as_str().xpect_eq("A till.");
	}
}
