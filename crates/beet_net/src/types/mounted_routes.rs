//! What a document mounts wherever it is instanced: the paths it writes, and
//! those of each document it renders.
//!
//! A document holding `<Route path="deploy">` mounts `deploy` beneath
//! whatever it is instanced under, so the path is part of what it offers and
//! another package's links rely on it. Its scene record holds what its own
//! body writes ([`RouteMounts`]), and the package record what that comes to
//! once every document it renders is followed ([`MountedRoutes`]), a
//! dependency's read off its own package record.
//!
//! Only a written path is seen: a tag whose Rust type mounts a path of its
//! own belongs to its crate. A `Router` is a url space of its own, so nothing
//! beneath one mounts into the document around it.
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use beet_core::prelude::*;

/// `org.beet.net#routeMounts`, on scene meta: the routes a document's own body
/// writes, hoisted by the first `Route` or `Router` it holds, and where each
/// document it renders sits among them.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Component,
	Reflect,
	LexiconDef,
	serde::Serialize,
	serde::Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct RouteMounts {
	/// Each route's path within the document, sorted and each once.
	pub paths: BTreeSet<SmolStr>,
	/// Each document rendered and the path it sits beneath, empty where that
	/// is the document's root.
	pub documents: Vec<DocumentMount>,
}

/// A document rendered beneath a route of another.
#[derive(
	Debug, Clone, PartialEq, Reflect, serde::Serialize, serde::Deserialize,
)]
pub struct DocumentMount {
	/// The document, package absolute.
	pub document: FwdPath,
	/// The path within the document rendering it.
	pub prefix: SmolStr,
}

/// `org.beet.net#mountedRoutes`, on a package record: every route each document
/// mounts beneath wherever it is instanced, by its path, a document mounting
/// none left out (see the [module](self) docs).
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Component,
	Reflect,
	LexiconDef,
	serde::Serialize,
	serde::Deserialize,
)]
#[reflect(Component, Default, LexiconDef, PackageMeta, Serialize, Deserialize)]
pub struct MountedRoutes(pub BTreeMap<FwdPath, BTreeSet<SmolStr>>);

impl RouteMounts {
	/// `path` beneath `prefix`, neither with a slash at its ends.
	pub fn join(prefix: &str, path: &str) -> SmolStr {
		let (prefix, path) = (prefix.trim_matches('/'), path.trim_matches('/'));
		match (prefix.is_empty(), path.is_empty()) {
			(true, _) => path.into(),
			(_, true) => prefix.into(),
			_ => format!("{prefix}/{path}").into(),
		}
	}
}

impl PackageMeta for MountedRoutes {
	fn apply(cx: &mut PackageMetaContext) -> Result {
		let mut fold = RoutesFold {
			cx,
			folded: default(),
			visiting: default(),
		};
		let mut mounted = BTreeMap::new();
		for document in fold.cx.documents {
			let routes = fold.of(document)?;
			if !routes.is_empty() {
				mounted.insert(document.clone(), routes);
			}
		}
		if !mounted.is_empty() {
			fold.cx.meta_mut::<Self>().0 = mounted;
		}
		Ok(())
	}

	fn leave_out(
		record: &mut EntityBodyRecord,
		documents: &BTreeSet<FwdPath>,
	) -> Result {
		if let Some(mut kept) = record.try_get::<Self>()? {
			kept.0.retain(|path, _| !documents.contains(path));
			record.insert(&kept)?;
		}
		OK
	}
}

/// Each document's routes, folded once through what it renders.
struct RoutesFold<'a, 'w> {
	cx: &'a mut PackageMetaContext<'w>,
	/// Each document folded so far.
	folded: BTreeMap<FwdPath, BTreeSet<SmolStr>>,
	/// The documents being folded, so a cycle ends.
	visiting: BTreeSet<FwdPath>,
}

impl RoutesFold<'_, '_> {
	/// What the document at `path` mounts: a dependency's as its own record
	/// says, any other's what its body writes and what it renders.
	fn of(&mut self, path: &FwdPath) -> Result<BTreeSet<SmolStr>> {
		if let Some(folded) = self.folded.get(path) {
			return folded.clone().xok();
		}
		if !self.visiting.insert(path.clone()) {
			return BTreeSet::new().xok();
		}
		let folded = match self.cx.dependency(path) {
			Some(dependency) => dependency
				.meta::<MountedRoutes>()?
				.and_then(|mounted| mounted.0.get(&dependency.file).cloned())
				.unwrap_or_default(),
			None => self.own(path)?,
		};
		self.visiting.remove(path);
		self.folded.insert(path.clone(), folded.clone());
		folded.xok()
	}

	fn own(&mut self, path: &FwdPath) -> Result<BTreeSet<SmolStr>> {
		let Some(scene) = self.cx.scenes.get(path) else {
			return BTreeSet::new().xok();
		};
		let mounts = match scene.try_get::<RouteMounts>()? {
			Some(mounts) => mounts,
			// it writes no route, so each document it renders sits at its root
			None => RouteMounts {
				paths: default(),
				documents: scene
					.try_get::<Imports>()?
					.unwrap_or_default()
					.0
					.into_iter()
					.filter(|(_, edge)| edge.instance && edge.rendered)
					.map(|(document, _)| DocumentMount {
						document,
						prefix: default(),
					})
					.collect(),
			},
		};
		let mut routes = mounts.paths;
		for mount in mounts.documents {
			for route in self.of(&mount.document)? {
				routes.insert(RouteMounts::join(&mount.prefix, &route));
			}
		}
		routes.xok()
	}
}
