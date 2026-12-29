//! The hosts a document fetches from as it renders, derived at compile, and
//! the check that a site declares every one its pages need.
//!
//! What a document needs is read off its scene: the [`AllowedHosts`] it holds,
//! the hosts a type it holds says it fetches from ([`ReachesHosts`]), and the
//! literal url of an element that loads one, ie an `<img src>`. The package
//! record's [`PageHosts`] folds that through everything the document renders
//! ([`RenderFold`]), a `<template>`'s rows too, since they render later.
//!
//! A site's own list stays the limit: a document holding a type that bounds
//! what it serves ([`ServesDocuments`], ie `AllowedHostsPolicy`) refuses the
//! compile where a document it serves needs a host its [`AllowedHosts`] lack,
//! naming the host and what needs it, so no package's widget adds a host to
//! a site unseen.
//!
//! ```mermaid
//! flowchart TD
//!     declared["AllowedHosts, ReachesHosts types and literal urls"] --> scene["SceneHosts, on each scene"]
//!     scene --> fold["PageHosts: each document's, with all it renders"]
//!     dep["a dependency's PageHosts"] --> fold
//!     fold --> check{"within the site's own AllowedHosts?"}
//!     check -->|no| refused["the compile refused, naming what needs it"]
//!     check -->|yes| policy["each page's own Content-Security-Policy"]
//! ```
use crate::prelude::*;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;
use bevy::reflect::CreateTypeData;

/// A type that fetches from hosts of its own as it renders, ie a widget
/// showing another service's pictures: registered as type data
/// (`#[reflect(ReachesHosts)]`), so a page holding it is allowed them and a
/// site lacking one is told at compile. Asked of the value, so one type may
/// need a host in one instance and none in another.
pub trait ReachesHosts: FromReflect {
	/// The hosts this value fetches from.
	fn hosts(&self) -> ReachedHosts;
}

/// The hosts a [`ReachesHosts`] fetches from.
#[derive(Debug, Clone, PartialEq)]
pub enum ReachedHosts {
	/// These alone.
	Named(AllowedHosts),
	/// Whichever its site allows, ie what shows other pages of the site.
	Any,
}

/// The type data of [`ReachesHosts`], read by the compiler's hoist.
#[derive(Debug, Clone, Copy)]
pub struct ReflectReachesHosts {
	hosts: fn(&dyn PartialReflect) -> Option<ReachedHosts>,
}

impl ReflectReachesHosts {
	/// The hosts `value`, one of the type, fetches from, `None` where it does
	/// not read as one.
	pub fn hosts(&self, value: &dyn PartialReflect) -> Option<ReachedHosts> {
		(self.hosts)(value)
	}
}

impl<T: ReachesHosts> CreateTypeData<T> for ReflectReachesHosts {
	fn create_type_data(_input: ()) -> Self {
		Self {
			hosts: |value| T::from_reflect(value).map(|value| value.hosts()),
		}
	}
}

/// A type serving documents of its package as pages, or as what wraps them, ie
/// a layout: registered as type data (`#[reflect(ServesDocuments)]`), so a
/// compile knows which documents a site's pages are.
pub trait ServesDocuments: FromReflect {
	/// What this value serves.
	fn served(&self) -> ServedDocuments;
}

/// The type data of [`ServesDocuments`], read by the compiler's hoist.
#[derive(Debug, Clone, Copy)]
pub struct ReflectServesDocuments {
	served: fn(&dyn PartialReflect) -> Option<ServedDocuments>,
}

impl ReflectServesDocuments {
	/// What `value`, one of the type, serves, `None` where it does not read as
	/// one.
	pub fn served(
		&self,
		value: &dyn PartialReflect,
	) -> Option<ServedDocuments> {
		(self.served)(value)
	}
}

impl<T: ServesDocuments> CreateTypeData<T> for ReflectServesDocuments {
	fn create_type_data(_input: ()) -> Self {
		Self {
			served: |value| T::from_reflect(value).map(|value| value.served()),
		}
	}
}

/// The documents a [`ServesDocuments`] serves.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Reflect,
	serde::Serialize,
	serde::Deserialize,
)]
pub struct ServedDocuments {
	/// Each document served by name.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub documents: Vec<DocPath>,
	/// Each folder whose documents are served.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub folders: Vec<ServedFolder>,
	/// Whether what is served is held to the hosts declared beside it.
	#[serde(default)]
	pub is_bounded: bool,
}

impl ServedDocuments {
	/// The documents `documents`.
	pub fn documents(documents: impl IntoIterator<Item = DocPath>) -> Self {
		Self {
			documents: documents.into_iter().collect(),
			..default()
		}
	}

	/// The documents of `folder` passing `filter`.
	pub fn folder(folder: FwdPath, filter: GlobFilter) -> Self {
		Self {
			folders: vec![ServedFolder { folder, filter }],
			..default()
		}
	}

	/// Whatever is served beside it, held to the hosts declared there.
	pub fn bounded() -> Self {
		Self {
			is_bounded: true,
			..default()
		}
	}

	fn is_empty(&self) -> bool { *self == Self::default() }

	fn extend(&mut self, other: Self) {
		self.documents.extend(other.documents);
		self.folders.extend(other.folders);
		self.is_bounded |= other.is_bounded;
	}

	/// Whether the document at `path` is among them.
	fn serves(&self, path: &FwdPath) -> bool {
		self.documents
			.iter()
			.any(|document| document.as_str() == path.as_str())
			|| self.folders.iter().any(|served| {
				path.strip_prefix(&served.folder)
					.is_some_and(|within| served.filter.passes(&within))
			})
	}
}

/// A folder of the package a [`ServesDocuments`] serves.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Reflect,
	serde::Serialize,
	serde::Deserialize,
)]
pub struct ServedFolder {
	/// The folder, a path in the package.
	pub folder: FwdPath,
	/// Which of its documents, each matched by its path within the folder.
	pub filter: GlobFilter,
}

/// One host a document needs, and what needs it.
#[derive(
	Debug, Clone, PartialEq, Eq, Reflect, serde::Serialize, serde::Deserialize,
)]
pub struct HostNeed {
	/// The host and its port.
	pub host: AllowedHost,
	/// What fetches from it, as a refusal names it, ie
	/// `<StandardSiteComments> in templates/ArticleLayout.bsx`.
	pub needed_by: SmolStr,
}

/// The hosts a document needs.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Reflect,
	serde::Serialize,
	serde::Deserialize,
)]
pub struct DocumentHosts {
	/// Each host once, by the first that needs it.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub needs: Vec<HostNeed>,
	/// Whether the page may need any host its site allows: an element loads a
	/// url only known as the page renders, ie a bound `<img src>`, or a type
	/// reaches [any](ReachedHosts::Any).
	#[serde(default)]
	pub is_open: bool,
}

impl DocumentHosts {
	/// Whether it needs nothing.
	pub fn is_empty(&self) -> bool { self.needs.is_empty() && !self.is_open }

	/// Add every host of `hosts`, fetched from by `needed_by`.
	pub fn insert(&mut self, hosts: &AllowedHosts, needed_by: &str) {
		for host in hosts.hosts() {
			self.push(HostNeed {
				host: host.clone(),
				needed_by: needed_by.into(),
			});
		}
	}

	/// Add what a type reaches, `needed_by` naming it.
	pub fn insert_reached(&mut self, reached: &ReachedHosts, needed_by: &str) {
		match reached {
			ReachedHosts::Named(hosts) => self.insert(hosts, needed_by),
			ReachedHosts::Any => self.is_open = true,
		}
	}

	fn push(&mut self, need: HostNeed) {
		if !self.needs.iter().any(|held| held.host == need.host) {
			self.needs.push(need);
		}
	}

	/// Add what `other` needs.
	pub fn extend(&mut self, other: Self) {
		for need in other.needs {
			self.push(need);
		}
		self.is_open |= other.is_open;
	}

	/// Add what the element `tag` loads by its attribute `key`, `value` its
	/// literal text and `None` where it is bound. An attribute that loads
	/// nothing, and a url of the page's own origin, add nothing.
	pub fn insert_attribute(
		&mut self,
		tag: &str,
		key: &str,
		value: Option<&str>,
		document: &FwdPath,
	) {
		let loads = matches!(
			(tag, key),
			(
				"img"
					| "source" | "video"
					| "audio" | "track"
					| "iframe" | "embed"
					| "script" | "input",
				"src"
			) | ("img" | "source", "srcset")
				| ("video", "poster")
				| ("object", "data")
		);
		if !loads {
			return;
		}
		let Some(value) = value else {
			self.is_open = true;
			return;
		};
		let urls = match key {
			// each candidate is a url and its descriptor
			"srcset" => value
				.split(',')
				.filter_map(|candidate| candidate.split_whitespace().next())
				.collect::<Vec<_>>(),
			_ => vec![value.trim()],
		};
		for host in urls.into_iter().filter_map(Self::url_host) {
			self.push(HostNeed {
				host,
				needed_by: format!("<{tag} {key}> in {document}").into(),
			});
		}
	}

	/// The host an absolute web url names, one with no scheme of its own, or
	/// `http:`, which a browser upgrades, read as `https:`.
	fn url_host(url: &str) -> Option<AllowedHost> {
		let rest = ["https://", "http://", "//"].iter().find_map(|scheme| {
			url.get(..scheme.len())
				.filter(|start| start.eq_ignore_ascii_case(scheme))
				.map(|_| &url[scheme.len()..])
		})?;
		let authority = rest.split(['/', '?', '#']).next()?;
		let authority = authority.rsplit('@').next()?;
		// a url may leave the port after its colon empty
		let authority = authority.strip_suffix(':').unwrap_or(authority);
		AllowedHost::parse(authority).ok()
	}
}

/// `org.beet.net#sceneHosts`, on scene meta: the hosts one document needs, the
/// list it declares and the documents it serves.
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
pub struct SceneHosts {
	/// What it needs, its declared hosts among them.
	#[serde(default, skip_serializing_if = "DocumentHosts::is_empty")]
	pub needed: DocumentHosts,
	/// The [`AllowedHosts`] it holds, joined, `None` where it holds none.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub declared: Option<AllowedHosts>,
	/// What it serves.
	#[serde(default, skip_serializing_if = "ServedDocuments::is_empty")]
	pub served: ServedDocuments,
}

impl SceneHosts {
	/// Whether the scene says nothing of hosts nor serves a document.
	pub fn is_empty(&self) -> bool { *self == Self::default() }

	/// Add the [`AllowedHosts`] `hosts` the document at `path` holds.
	pub fn declare(&mut self, hosts: &AllowedHosts, path: &FwdPath) {
		self.needed
			.insert(hosts, &format!("<AllowedHosts> in {path}"));
		self.declared.get_or_insert_default().extend(hosts);
	}

	/// Add what a type the document at `path` holds serves, each document
	/// resolved against it.
	///
	/// ## Errors
	/// Errors when a document climbs above the package.
	pub fn serve(
		&mut self,
		mut served: ServedDocuments,
		path: &FwdPath,
	) -> Result {
		for document in &mut served.documents {
			*document = document.resolve(path)?.into();
		}
		self.served.extend(served);
		OK
	}
}

/// `org.beet.net#pageHosts`, on a package record: the hosts each document
/// needs with everything it renders, by its path, one needing none left out
/// (see the [module](self) docs). Read by a route serving a document, whose
/// page is so allowed what it uses and no more. Held, empty or not, by every
/// package with a site that bounds its pages.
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
pub struct PageHosts(pub BTreeMap<FwdPath, DocumentHosts>);

impl PageHosts {
	/// What the document at `path` needs.
	pub fn get(&self, path: &FwdPath) -> Option<&DocumentHosts> {
		self.0.get(path)
	}

	/// Refuse a document the site at `site` serves needing a host its `limit`
	/// lacks.
	fn refuse_beyond(
		&self,
		site: &FwdPath,
		limit: &AllowedHosts,
		served: &ServedDocuments,
	) -> Result {
		let mut missing = BTreeMap::<String, Vec<String>>::new();
		for (path, hosts) in &self.0 {
			if path != site && !served.serves(path) {
				continue;
			}
			for need in &hosts.needs {
				if !limit.covers(&need.host) {
					let needed_by = need.needed_by.to_string();
					let by = missing.entry(need.host.to_string()).or_default();
					if !by.contains(&needed_by) {
						by.push(needed_by);
					}
				}
			}
		}
		if missing.is_empty() {
			return OK;
		}
		bevybail!(
			"the site `{site}` serves needs hosts its `AllowedHosts` lack, so a browser would block them:\n{}\nAdd each to the site's `AllowedHosts`, or remove what needs it.",
			missing
				.into_iter()
				.map(|(host, by)| format!(
					"- `{host}`, needed by {}",
					by.join(", ")
				))
				.collect::<Vec<_>>()
				.join("\n")
		)
	}
}

impl PackageMeta for PageHosts {
	fn apply(cx: &mut PackageMetaContext) -> Result {
		let mut hosts = Self(HostsFold.fold_documents(cx)?);
		hosts.0.retain(|_, needed| !needed.is_empty());
		let mut is_bounded = false;
		for (site, scope) in SiteFold.fold_documents(cx)? {
			// the document holding the bound itself, never one rendering it
			let bounds = cx
				.scenes
				.get(&site)
				.map(|scene| scene.try_get::<SceneHosts>())
				.transpose()?
				.flatten()
				.is_some_and(|scene| scene.served.is_bounded);
			if !bounds {
				continue;
			}
			is_bounded = true;
			if let Some(limit) = &scope.declared {
				hosts.refuse_beyond(&site, limit, &scope.served)?;
			}
		}
		if is_bounded || !hosts.0.is_empty() {
			*cx.meta_mut::<Self>() = hosts;
		}
		OK
	}
}

/// What each document needs with everything it renders.
struct HostsFold;

impl RenderFold for HostsFold {
	type Part = DocumentHosts;
	const HELD: bool = true;

	fn own_part(
		&self,
		_cx: &PackageMetaContext,
		_path: &FwdPath,
		scene: &EntityBodyRecord,
	) -> Result<DocumentHosts> {
		scene
			.try_get::<SceneHosts>()?
			.unwrap_or_default()
			.needed
			.xok()
	}

	/// The dependency's, each need naming the document this package knows it
	/// by.
	fn dependency_part(
		&self,
		dependency: &DependencyDocument,
		path: &FwdPath,
	) -> Result<DocumentHosts> {
		let mut hosts = dependency
			.meta::<PageHosts>()?
			.and_then(|hosts| hosts.get(&dependency.file).cloned())
			.unwrap_or_default();
		for need in &mut hosts.needs {
			need.needed_by =
				format!("{}, which `{path}` renders", need.needed_by).into();
		}
		hosts.xok()
	}

	fn merge(
		&self,
		mut part: DocumentHosts,
		rendered: DocumentHosts,
	) -> Result<DocumentHosts> {
		part.extend(rendered);
		part.xok()
	}
}

/// What each document declares and serves with everything it renders, so a site
/// may keep its hosts or its routes in documents of their own.
struct SiteFold;

impl RenderFold for SiteFold {
	type Part = SceneHosts;
	const HELD: bool = true;

	fn own_part(
		&self,
		_cx: &PackageMetaContext,
		_path: &FwdPath,
		scene: &EntityBodyRecord,
	) -> Result<SceneHosts> {
		scene.try_get::<SceneHosts>()?.unwrap_or_default().xok()
	}

	/// The hosts a dependency's document declares, what it serves being its
	/// own package's to bound.
	fn dependency_part(
		&self,
		_dependency: &DependencyDocument,
		_path: &FwdPath,
	) -> Result<SceneHosts> {
		SceneHosts::default().xok()
	}

	fn merge(
		&self,
		mut part: SceneHosts,
		rendered: SceneHosts,
	) -> Result<SceneHosts> {
		if let Some(declared) = &rendered.declared {
			part.declared.get_or_insert_default().extend(declared);
		}
		part.served.extend(rendered.served);
		part.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// What `<{tag} {key}={value}>` needs, a `None` value bound.
	fn attribute(
		tag: &str,
		key: &str,
		value: Option<&str>,
	) -> (Vec<String>, bool) {
		let mut hosts = DocumentHosts::default();
		hosts.insert_attribute(
			tag,
			key,
			value,
			&FwdPath::new("page.bsx").unwrap(),
		);
		(
			hosts
				.needs
				.iter()
				.map(|need| need.host.to_string())
				.collect(),
			hosts.is_open,
		)
	}

	#[beet_core::test]
	fn reads_the_host_of_what_an_element_loads() {
		for (tag, key, value, expected) in [
			("img", "src", "https://a.example/b.png", vec!["a.example"]),
			("iframe", "src", "//a.example?b", vec!["a.example"]),
			("video", "src", "HTTP://a.example/b", vec!["a.example"]),
			("img", "src", "https://a.example:8443", vec![
				"a.example:8443",
			]),
			("img", "src", "https://[::1]:80/b", vec!["[::1]:80"]),
			(
				"img",
				"srcset",
				"https://a.example/1.png 1x, https://b.example/2.png 2x",
				vec!["a.example", "b.example"],
			),
			("img", "src", "/assets/b.png", vec![]),
			("img", "src", "data:image/png;base64,//a", vec![]),
			("a", "href", "https://a.example", vec![]),
		] {
			attribute(tag, key, Some(value)).xpect_eq((
				expected.into_iter().map(String::from).collect(),
				false,
			));
		}
	}

	/// A url only known as the page renders may be any the site allows.
	#[beet_core::test]
	fn a_bound_url_is_open() {
		attribute("img", "src", None).xpect_eq((vec![], true));
		attribute("a", "href", None).xpect_eq((vec![], false));
	}
}
