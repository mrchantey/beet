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
//! a site unseen. A script file of another site runs with all its page's access,
//! so one refuses the compile wherever its site is not among those
//! [`AllowedHosts`], a site bounding nothing else too.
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
use alloc::collections::BTreeSet;
use beet_core::prelude::*;
use bevy::reflect::CreateTypeData;

/// A type that fetches from hosts of its own as it renders, ie a widget
/// showing another service's pictures: registered as type data
/// (`#[reflect(ReachesHosts)]`), so a page holding it is allowed them and a
/// site lacking one is told at compile. A type rendering an element that loads
/// from elsewhere registers it, since a compile reads what a document writes
/// and never what a type renders. Asked of the value, so one type may need a
/// host in one instance and none in another.
pub trait ReachesHosts: FromReflect {
	/// The hosts this value fetches from.
	fn hosts(&self) -> ReachedHosts;
}

/// What the page's opening shows of its metadata, the picture and the video's
/// player, and a listing of the page its picture, so a site lacking a host of
/// them is told as it compiles.
impl ReachesHosts for DocMeta {
	fn hosts(&self) -> ReachedHosts {
		let player = self
			.video_url
			.as_ref()
			.and_then(DocMeta::youtube_id)
			.map(|_| DocMeta::YOUTUBE_PLAYER_HOST);
		let picture = self.social_image_url();
		let picture = picture.as_ref().and_then(|url| url.host());
		player
			.into_iter()
			.chain(picture)
			.map(AllowedHost::new)
			.xmap(AllowedHosts::new)
			.xmap(ReachedHosts::Named)
	}
}

/// The hosts a [`ReachesHosts`] fetches from.
#[derive(Debug, Clone, PartialEq)]
pub enum ReachedHosts {
	/// These alone.
	Named(AllowedHosts),
	/// Whichever its site allows, ie what shows other pages of the site, or a
	/// picture its page's frontmatter names.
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

/// A type that says which documents a site's pages are: one serving them, as
/// pages or as the layout wrapping them, or one holding whatever is served
/// beside it to the hosts declared there, ie `AllowedHostsPolicy`. Registered
/// as type data (`#[reflect(ServesDocuments)]`), so a compile knows it.
pub trait ServesDocuments: FromReflect {
	/// What this value serves, and whether it bounds what is.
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

	/// The documents of `folder`.
	pub fn folder(folder: ServedFolder) -> Self {
		Self {
			folders: vec![folder],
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

	/// Whether the package's document at `path` is among them.
	fn serves(&self, path: &FwdPath) -> bool {
		self.names(path)
			|| self.folders.iter().any(|folder| folder.serves(path))
	}

	/// Whether the document at `path`, this package's or a dependency's, is
	/// served by name, an extension left off completing.
	fn names(&self, path: &FwdPath) -> bool {
		self.documents
			.iter()
			.any(|document| Self::is_named(document, path))
	}

	/// Whether `document`, an extension left off completing, names `path`.
	fn is_named(document: &DocPath, path: &FwdPath) -> bool {
		document.fwd_path().is_ok_and(|document| {
			!FileIndex::completions_among([path], &document).is_empty()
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
	/// The extensions its pages are of, a document of any other being none.
	pub extensions: Vec<SmolStr>,
}

impl ServedFolder {
	/// Whether the package's document at `path` is one of its pages.
	fn serves(&self, path: &FwdPath) -> bool {
		path.strip_prefix(&self.folder).is_some_and(|within| {
			self.filter.passes(&within)
				&& within.extension().is_some_and(|extension| {
					self.extensions.iter().any(|page| page == extension)
				})
		})
	}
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

/// A script file of another site a document runs in its page, with all the
/// page's access, and what names it.
#[derive(
	Debug, Clone, PartialEq, Eq, Reflect, serde::Serialize, serde::Deserialize,
)]
pub struct ScriptNeed {
	/// The site it comes from.
	pub host: AllowedHost,
	/// Its address over `https:`, less its query, as a page's policy names it.
	pub src: SmolStr,
	/// What names it, ie `<script src> in templates/Layout.bsx`.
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
	/// Each script file of another site it names, once.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub scripts: Vec<ScriptNeed>,
	/// Whether the page may need any host its site allows: an element loads a
	/// url only known as the page renders, ie a bound `<img src>`, or a type
	/// reaches [any](ReachedHosts::Any).
	#[serde(default)]
	pub is_open: bool,
	/// The [`AllowedHosts`] it holds, joined, `None` where it holds none: the
	/// limit of a site rendering it, so a site may keep its hosts in a document
	/// of their own, another package's too.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub declared: Option<AllowedHosts>,
}

impl DocumentHosts {
	/// Whether it needs nothing and declares nothing.
	pub fn is_empty(&self) -> bool { *self == Self::default() }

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

	fn push_script(&mut self, need: ScriptNeed) {
		if !self.scripts.iter().any(|held| held.src == need.src) {
			self.scripts.push(need);
		}
	}

	/// Add what `other` needs and declares.
	pub fn extend(&mut self, other: Self) {
		for need in other.needs {
			self.push(need);
		}
		for need in other.scripts {
			self.push_script(need);
		}
		self.is_open |= other.is_open;
		if let Some(declared) = &other.declared {
			self.declared.get_or_insert_default().extend(declared);
		}
	}

	/// Add what the element `tag` loads by its attribute `key`, `value` its
	/// literal text and `None` where it is bound. An attribute that loads
	/// nothing, and a url naming no host, ie a relative one, add nothing; a
	/// host that does not read, ie one not written in punycode, may be any.
	pub fn insert_attribute(
		&mut self,
		tag: &str,
		key: &str,
		value: Option<&str>,
		document: &FwdPath,
	) {
		// a browser reads either in any case
		let (tag, key) = (tag.to_ascii_lowercase(), key.to_ascii_lowercase());
		let (tag, key) = (tag.as_str(), key.as_str());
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
				// an svg's script names its file so
				| ("link" | "script", "href")
				| ("script", "xlink:href")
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
		let needed_by = SmolStr::from(format!("<{tag} {key}> in {document}"));
		for (url, host) in urls
			.into_iter()
			.filter_map(|url| Self::url_host(url).map(|host| (url, host)))
		{
			match host {
				Ok(host) => {
					if tag == "script" {
						self.push_script(ScriptNeed {
							host: host.clone(),
							src: Self::script_src(&host, url),
							needed_by: needed_by.clone(),
						});
					}
					self.push(HostNeed {
						host,
						needed_by: needed_by.clone(),
					});
				}
				Err(_) => self.is_open = true,
			}
		}
	}

	/// The absolute web `url` of a script file of `host` as a policy names it:
	/// over `https:`, less its query, a character that would end it encoded, and
	/// with no file named, one no address matches, since a policy reads an
	/// address ending in `/` as all beneath it.
	fn script_src(host: &AllowedHost, url: &str) -> SmolStr {
		let path = url
			.split_once("//")
			.map_or(url, |(_, rest)| rest)
			.split(['?', '#'])
			.next()
			.and_then(|rest| rest.split_once('/'))
			.map(|(_, path)| path)
			.unwrap_or_default()
			.replace(';', "%3B")
			.replace(',', "%2C")
			.replace(char::is_whitespace, "%20");
		let file = match path.is_empty() || path.ends_with('/') {
			true => format!("{path}index"),
			false => path,
		};
		format!("{}/{file}", host.origin()).into()
	}

	/// The host an absolute web url names, one with no scheme of its own, or
	/// `http:`, which a browser upgrades, read as `https:`, `None` where it
	/// names none.
	///
	/// ## Errors
	/// Errors on a host that does not read.
	fn url_host(url: &str) -> Option<Result<AllowedHost>> {
		let rest = ["https://", "http://", "//"].iter().find_map(|scheme| {
			url.get(..scheme.len())
				.filter(|start| start.eq_ignore_ascii_case(scheme))
				.map(|_| &url[scheme.len()..])
		})?;
		let authority = rest.split(['/', '?', '#']).next()?;
		let authority = authority.rsplit('@').next()?;
		// a url may leave the port after its colon empty
		let authority = authority.strip_suffix(':').unwrap_or(authority);
		Some(AllowedHost::parse(authority))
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
		self.needed.declared.get_or_insert_default().extend(hosts);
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
/// (see the [module](self) docs). A layout is a document of its own, so a page
/// needs what its document and each layout wrapping it do, joined by whatever
/// answers the page. Held, empty or not, by every package with a site that
/// bounds its pages; a dependency without one needs no host.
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

	/// Refuse a document `served` by name that none of `documents`, all in
	/// reach of the site in `site`, is: one not found was never held to the
	/// site's hosts, and no page renders of it.
	fn refuse_unfound<'a>(
		site: &FwdPath,
		served: &ServedDocuments,
		documents: impl Iterator<Item = &'a FwdPath> + Clone,
	) -> Result {
		let unfound = served
			.documents
			.iter()
			.filter(|served| {
				!documents
					.clone()
					.any(|path| ServedDocuments::is_named(served, path))
			})
			.map(|served| format!("`{served}`"))
			.collect::<Vec<_>>();
		if !unfound.is_empty() {
			bevybail!(
				"the site in `{site}` serves what names no document of its package nor one a dependency exports, so its hosts are unknown: {}",
				unfound.join(", ")
			);
		}
		OK
	}

	/// Refuse the script files of other sites the documents a site in `site`
	/// serves name, `served`, that are of none it declares, `declared`.
	fn refuse_scripts<'a>(
		site: &FwdPath,
		declared: Option<&AllowedHosts>,
		served: impl IntoIterator<Item = &'a DocumentHosts>,
	) -> Result {
		let scripts = served
			.into_iter()
			.flat_map(|hosts| &hosts.scripts)
			.filter(|script| {
				!declared.is_some_and(|declared| declared.covers(&script.host))
			})
			.map(|script| format!("- `{}`, {}", script.src, script.needed_by))
			.collect::<Vec<_>>();
		if scripts.is_empty() {
			return OK;
		}
		bevybail!(
			"the pages of the site in `{site}` run script files of other sites, which run in the page with all of its access, so a browser blocks each its site does not declare:\n{}\nDeclare the sites on its router, ie `<Router {{AllowedHosts{{hosts:[\"example.org\"]}}}}>`, or serve the file from the package.",
			scripts.join("\n")
		)
	}

	/// Refuse what the documents a site serves need, `served`, where its
	/// `limit` lacks a host, `site` the document holding both.
	fn refuse_beyond<'a>(
		site: &FwdPath,
		limit: &AllowedHosts,
		served: impl IntoIterator<Item = &'a DocumentHosts>,
	) -> Result {
		let mut missing = BTreeMap::<String, Vec<String>>::new();
		for hosts in served {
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
			"the pages of the site in `{site}` need hosts its `AllowedHosts` lack, which a browser would block:\n{}\nAdd each to the site's `AllowedHosts`, or remove what needs it.",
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
		// a site's routes may be in documents of their own, so what one serves is
		// held to the hosts of any above it
		let mut declared = HashSet::<FwdPath>::default();
		let mut undeclared = Vec::new();
		for (site, served) in ServedFold.fold_documents(cx)? {
			// the document holding the bound itself, never one rendering it
			let bounds = cx
				.scenes
				.get(&site)
				.map(|scene| scene.try_get::<SceneHosts>())
				.transpose()?
				.flatten()
				.is_some_and(|scene| scene.served.is_bounded);
			is_bounded |= bounds;
			let limit =
				hosts.get(&site).and_then(|hosts| hosts.declared.clone());
			if bounds && limit.is_some() {
				Self::refuse_unfound(
					&site,
					&served,
					cx.documents.iter().chain(cx.dependencies.keys()),
				)?;
			}
			let own = hosts
				.0
				.iter()
				.filter(|(path, _)| **path == site || served.serves(path))
				.map(|(path, hosts)| (path.clone(), hosts.clone()));
			let of_dependencies = cx
				.dependencies
				.iter()
				.filter(|(path, _)| served.names(path))
				.map(|(path, document)| {
					(path.clone(), HostsFold.dependency_part(document, path)?)
						.xok()
				})
				.collect::<Result<Vec<_>>>()?;
			let pages = own.chain(of_dependencies).collect::<Vec<_>>();
			let needed = pages.iter().map(|(_, hosts)| hosts);
			match limit {
				Some(limit) if bounds => {
					Self::refuse_beyond(&site, &limit, needed)?
				}
				_ if served.is_empty() => continue,
				Some(limit) => {
					Self::refuse_scripts(&site, Some(&limit), needed)?
				}
				None => {
					undeclared.push((site, pages));
					continue;
				}
			}
			declared.extend(pages.into_iter().map(|(path, _)| path));
		}
		for (site, pages) in &undeclared {
			Self::refuse_scripts(
				site,
				None,
				pages
					.iter()
					.filter(|(path, _)| !declared.contains(path))
					.map(|(_, hosts)| hosts),
			)?;
		}
		if is_bounded || !hosts.0.is_empty() {
			*cx.meta_mut::<Self>() = hosts;
		}
		OK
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

/// What each document needs with everything it renders.
struct HostsFold;

impl RenderFold for HostsFold {
	type Part = DocumentHosts;
	const APART: bool = true;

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
		let hosts_by = hosts.needs.iter_mut().map(|need| &mut need.needed_by);
		let scripts_by =
			hosts.scripts.iter_mut().map(|need| &mut need.needed_by);
		for needed_by in hosts_by.chain(scripts_by) {
			*needed_by =
				format!("{needed_by} of the package `{path}` comes from")
					.into();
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

/// What each document serves with everything it renders, so a site may keep its
/// routes in documents of their own.
struct ServedFold;

impl RenderFold for ServedFold {
	type Part = ServedDocuments;
	const APART: bool = true;

	fn own_part(
		&self,
		_cx: &PackageMetaContext,
		_path: &FwdPath,
		scene: &EntityBodyRecord,
	) -> Result<ServedDocuments> {
		scene
			.try_get::<SceneHosts>()?
			.unwrap_or_default()
			.served
			.xok()
	}

	/// None, a dependency's record saying what its documents need and never
	/// which its routes serve: such a page is held to the site's hosts as it is
	/// answered, not by the compile.
	fn dependency_part(
		&self,
		_dependency: &DependencyDocument,
		_path: &FwdPath,
	) -> Result<ServedDocuments> {
		ServedDocuments::default().xok()
	}

	fn merge(
		&self,
		mut part: ServedDocuments,
		rendered: ServedDocuments,
	) -> Result<ServedDocuments> {
		part.extend(rendered);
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
			("link", "href", "https://a.example/b.css", vec!["a.example"]),
		] {
			attribute(tag, key, Some(value)).xpect_eq((
				expected.into_iter().map(String::from).collect(),
				false,
			));
		}
	}

	/// A script file is known by its address as a policy names it, one naming no
	/// file never reading as its whole site.
	#[beet_core::test]
	fn reads_the_address_of_a_script_file() {
		for (src, expected) in [
			("//a.example/b.js?v=1#c", "https://a.example/b.js"),
			(
				"http://a.example:8443/b;c,d.js",
				"https://a.example:8443/b%3Bc%2Cd.js",
			),
			("https://a.example", "https://a.example/index"),
			("https://a.example/lib/", "https://a.example/lib/index"),
			("https://A.example:/b.js", "https://a.example/b.js"),
			("https://farmer@a.example/b.js", "https://a.example/b.js"),
		] {
			let mut hosts = DocumentHosts::default();
			hosts.insert_attribute(
				"SCRIPT",
				"Src",
				Some(src),
				&FwdPath::new("page.bsx").unwrap(),
			);
			hosts.scripts[0].src.as_str().xpect_eq(expected);
		}
	}

	/// A host that does not read is never taken for none.
	#[beet_core::test]
	fn an_unread_host_is_open() {
		attribute("img", "src", Some("https://bücher.example/a.png"))
			.xpect_eq((vec![], true));
	}

	/// A url only known as the page renders may be any the site allows.
	#[beet_core::test]
	fn a_bound_url_is_open() {
		attribute("img", "src", None).xpect_eq((vec![], true));
		attribute("a", "href", None).xpect_eq((vec![], false));
	}
}
