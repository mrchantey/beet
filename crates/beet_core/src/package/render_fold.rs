//! [`RenderFold`]: a fact about a document that depends on everything it
//! renders, derived at compile.
//!
//! ```mermaid
//! flowchart TD
//!     own["a document's own part, off its scene record"] --> merge[merged]
//!     rendered["the part of each document it instances"] --> merge
//!     dep["a dependency's, off that dependency's package record"] --> merge
//!     merge --> meta["the package meta deriving it, by document"]
//! ```
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;

/// A fact about a document that depends on everything it renders: its own
/// part merged with that of every document it instances, ie the request params
/// a page reads. A [`PackageMeta`] derives it with
/// [`fold_documents`](Self::fold_documents), so it is on the package record
/// and derived again by a kept edit.
///
/// The walk is the compiler's: each document is folded once however many
/// render it, a dependency's document is read off its own package record since
/// only that package's compile saw what it renders, and a cycle ends, being
/// refused elsewhere.
pub trait RenderFold {
	/// What one document contributes, and what a fold of several comes to. The
	/// default is the part of a document contributing nothing.
	type Part: Default + Clone;

	/// Whether what renders apart from the document counts: a document instanced
	/// inside a `<template>`, rendering later as a clone per row, and one a
	/// component holds unbuilt ([`ImportEdge::held`]), ie in a server island.
	/// Not by default.
	const APART: bool = false;

	/// The part of this package's document at `path` alone, whose scene
	/// record is `scene`.
	///
	/// ## Errors
	/// Errors when the scene's meta does not read, or its parts disagree.
	fn own_part(
		&self,
		cx: &PackageMetaContext,
		path: &FwdPath,
		scene: &EntityBodyRecord,
	) -> Result<Self::Part>;

	/// The part the dependency's document `dependency`, named `path` by this
	/// package, was folded to by its own compile.
	///
	/// ## Errors
	/// Errors when the dependency's package meta does not read.
	fn dependency_part(
		&self,
		dependency: &DependencyDocument,
		path: &FwdPath,
	) -> Result<Self::Part>;

	/// `part` with that of a document it renders, `rendered`.
	///
	/// ## Errors
	/// Errors where the two disagree.
	fn merge(
		&self,
		part: Self::Part,
		rendered: Self::Part,
	) -> Result<Self::Part>;

	/// What each of this package's documents folds to, by its path.
	///
	/// ## Errors
	/// Errors as a part does, naming the document rendering what disagrees.
	fn fold_documents(
		&self,
		cx: &PackageMetaContext,
	) -> Result<BTreeMap<FwdPath, Self::Part>> {
		let mut walk = RenderWalk {
			fold: self,
			cx,
			folded: default(),
			visiting: default(),
			is_cut: false,
		};
		cx.documents
			.iter()
			.map(|document| (document.clone(), walk.of(document)?).xok())
			.collect()
	}
}

/// The walk of one [`RenderFold`].
struct RenderWalk<'a, 'w, Fold: RenderFold + ?Sized> {
	fold: &'a Fold,
	cx: &'a PackageMetaContext<'w>,
	/// Each document folded so far.
	folded: BTreeMap<FwdPath, Fold::Part>,
	/// The documents being folded, so a cycle ends.
	visiting: BTreeSet<FwdPath>,
	/// Whether the walk under way met a document it is still folding, so what
	/// it folded beneath that one lacks a part and is no other's to reuse.
	is_cut: bool,
}

impl<Fold: RenderFold + ?Sized> RenderWalk<'_, '_, Fold> {
	/// What the document at `path` folds to.
	fn of(&mut self, path: &FwdPath) -> Result<Fold::Part> {
		if let Some(folded) = self.folded.get(path) {
			return folded.clone().xok();
		}
		if !self.visiting.insert(path.clone()) {
			self.is_cut = true;
			return Fold::Part::default().xok();
		}
		let folded = match self.cx.dependency(path) {
			Some(dependency) => self.fold.dependency_part(dependency, path)?,
			None => self.of_own(path)?,
		};
		self.visiting.remove(path);
		// the document the walk began at is whole however it ended
		if self.visiting.is_empty() {
			self.is_cut = false;
		}
		if !self.is_cut {
			self.folded.insert(path.clone(), folded.clone());
		}
		folded.xok()
	}

	/// What this package's document at `path` folds to: its own part, then
	/// that of each document it renders.
	fn of_own(&mut self, path: &FwdPath) -> Result<Fold::Part> {
		let Some(scene) = self.cx.scenes.get(path) else {
			return Fold::Part::default().xok();
		};
		let mut part = self.fold.own_part(self.cx, path, scene)?;
		let imports = scene.try_get::<Imports>()?.unwrap_or_default();
		for (target, _) in imports.0.into_iter().filter(|(_, edge)| {
			edge.rendered || (Fold::APART && (edge.instance || edge.held))
		}) {
			let rendered = self.of(&target)?;
			part = self.fold.merge(part, rendered).map_err(|err| {
				bevyhow!("{path}, rendering `{target}`: {err}")
			})?;
		}
		part.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use alloc::collections::BTreeMap;

	/// Lists the documents a document renders, itself first.
	struct Rendered<const APART: bool>;

	impl<const APART: bool> RenderFold for Rendered<APART> {
		type Part = Vec<FwdPath>;
		const APART: bool = APART;
		fn own_part(
			&self,
			_cx: &PackageMetaContext,
			path: &FwdPath,
			_scene: &EntityBodyRecord,
		) -> Result<Self::Part> {
			vec![path.clone()].xok()
		}
		fn dependency_part(
			&self,
			dependency: &DependencyDocument,
			path: &FwdPath,
		) -> Result<Self::Part> {
			vec![path.clone(), dependency.file.clone()].xok()
		}
		fn merge(
			&self,
			mut part: Self::Part,
			rendered: Self::Part,
		) -> Result<Self::Part> {
			if rendered.contains(&FwdPath::new("refused.bsx")?) {
				bevybail!("refused");
			}
			for path in rendered {
				if !part.contains(&path) {
					part.push(path);
				}
			}
			part.xok()
		}
	}

	/// What `fold` makes of `documents`, each with the documents it instances,
	/// one led by `<` inside a template and `dep/` a dependency's.
	fn folded(
		fold: impl RenderFold<Part = Vec<FwdPath>>,
		documents: &[(&str, &[&str])],
	) -> Result<BTreeMap<String, String>> {
		let path = |path: &str| FwdPath::new(path).unwrap();
		let mut scenes = BTreeMap::new();
		let mut dependencies = BTreeMap::new();
		for (document, instances) in documents {
			let mut imports = Imports::default();
			for instance in *instances {
				let target = instance.trim_start_matches('<');
				if target.starts_with("dep/") {
					dependencies.insert(path(target), DependencyDocument {
						file: path("inner.bsx"),
						package: EntityBodyRecord::new(
							PackageRecord::COLLECTION,
						)
						.into(),
					});
				}
				imports.insert(path(target), ImportEdge {
					instance: true,
					rendered: !instance.starts_with('<'),
					..default()
				});
			}
			let mut record = EntityBodyRecord::new(SceneRecord::COLLECTION);
			record.insert(&imports)?;
			scenes.insert(path(document), record);
		}
		let mut world = World::new();
		let meta = world.spawn_empty().id();
		let paths = scenes.keys().cloned().collect::<Vec<_>>();
		fold.fold_documents(&PackageMetaContext {
			world: &mut world,
			files: &default(),
			documents: &paths,
			scenes: &scenes,
			dependencies: &dependencies,
			schema_defs: &default(),
			meta,
		})?
		.into_iter()
		.map(|(document, rendered)| {
			(
				document.to_string(),
				rendered
					.iter()
					.map(|path| path.to_string())
					.collect::<Vec<_>>()
					.join(" "),
			)
		})
		.collect::<BTreeMap<_, _>>()
		.xok()
	}

	const DOCUMENTS: &[(&str, &[&str])] = &[
		("a.bsx", &["b.bsx", "dep/x.bsx", "<row.bsx"]),
		("b.bsx", &["c.bsx"]),
		("c.bsx", &["b.bsx"]),
		("row.bsx", &[]),
	];

	/// A document folds what it instances at any depth, a dependency's off its
	/// record and a cycle ending, but not what a template holds.
	#[crate::test]
	fn folds_what_a_document_renders() {
		let folded = folded(Rendered::<false>, DOCUMENTS).unwrap();
		folded["a.bsx"]
			.as_str()
			.xpect_eq("a.bsx b.bsx c.bsx dep/x.bsx inner.bsx");
		// each of two rendering one another holds both, whichever came first
		folded["b.bsx"].as_str().xpect_eq("b.bsx c.bsx");
		folded["c.bsx"].as_str().xpect_eq("c.bsx b.bsx");
		folded["row.bsx"].as_str().xpect_eq("row.bsx");
	}

	#[crate::test]
	fn folds_a_templates_rows_where_they_count() {
		folded(Rendered::<true>, DOCUMENTS).unwrap()["a.bsx"]
			.as_str()
			.xpect_eq("a.bsx b.bsx c.bsx dep/x.bsx inner.bsx row.bsx");
	}

	#[crate::test]
	fn a_disagreement_names_who_renders_it() {
		folded(Rendered::<false>, &[
			("a.bsx", &["refused.bsx"]),
			("refused.bsx", &[]),
		])
		.unwrap_err()
		.to_string()
		.xpect_contains("a.bsx, rendering `refused.bsx`: refused");
	}
}
