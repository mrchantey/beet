//! Who a document credits, each by the name their own document gives now.
//!
//! A document's [`authors`](DocMeta::authors) are the paths of the documents
//! describing its [`Actor`]s, never their names, so a name is written once and
//! read off the package record wherever it shows: a new title on
//! `actors/ada.md` is the name in every byline, social card and feed of the
//! package, and no page fetches the document to know it.

#[cfg(feature = "scene")]
use crate::prelude::*;
use beet_core::prelude::*;
#[cfg(feature = "scene")]
use beet_scene::prelude::*;

/// An [`Actor`]'s document as its package lists it: who they are, read with no
/// document fetched.
#[derive(Debug, Clone, PartialEq, Eq, Reflect)]
pub struct ListedActor {
	/// The document's path in its package, ie `actors/ada.md`.
	pub path: FwdPath,
	/// What they are.
	pub actor: Actor,
	/// The document's own metadata, whose title is their name.
	pub meta: DocMeta,
	/// The account that is theirs, `None` where they have none.
	pub identity: Option<AtprotoIdentity>,
}

impl ListedActor {
	/// The name they go by: their document's title, else its file's name.
	pub fn name(&self) -> SmolStr {
		self.meta
			.title
			.as_deref()
			.map(SmolStr::from)
			.or_else(|| self.path.file_title().map(SmolStr::from))
			.unwrap_or_else(|| self.path.as_str().into())
	}
}

#[cfg(feature = "scene")]
impl ListedActor {
	/// The actor the document `mirror` was read from describes, `None` where
	/// it describes nobody.
	pub fn read(mirror: &FrontmatterMirror) -> Option<Self> {
		Self {
			path: mirror.path().clone(),
			actor: *mirror.get::<Actor>()?,
			meta: mirror.doc().cloned().unwrap_or_default(),
			identity: mirror.get::<AtprotoIdentity>().cloned(),
		}
		.xsome()
	}
}

/// Who a document credits, in the order its header shows them.
#[derive(Debug, Default, Clone, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub struct Credits {
	/// Its [`authors`](DocMeta::authors), in credit order.
	pub authors: Vec<ListedActor>,
	/// Whoever it credits by name alone ([`DocMeta::byline`]).
	pub byline: Option<SmolStr>,
}

impl Credits {
	/// What stands between two names.
	pub const BETWEEN_NAMES: &'static str = ", ";
	/// What stands between the names and the day of publication.
	pub const BEFORE_DATE: &'static str = " · ";

	/// Every name credited, each author's then the one credited by name alone.
	pub fn names(&self) -> Vec<SmolStr> {
		self.authors
			.iter()
			.map(ListedActor::name)
			.chain(self.byline.clone())
			.collect()
	}

	/// The names as one line, joined by `, `, `None` where nobody is
	/// credited: what a feed item or a listing's entry shows.
	pub fn joined(&self) -> Option<String> {
		let names = self.names();
		(!names.is_empty()).then(|| names.join(Self::BETWEEN_NAMES))
	}

	/// The [names](Self::joined) and the day of publication, `created`, each
	/// where there is one, ie `Beet Lover` then `11 July 2025`.
	pub fn parts(&self, created: Option<PrecisionDate>) -> Vec<String> {
		[self.joined(), created.map(|created| created.format_long())]
			.into_iter()
			.flatten()
			.collect()
	}

	/// The [`parts`](Self::parts) as the one uppercase line set beneath a
	/// title, ie `BEET LOVER · 11 JULY 2025`, `None` where there are none.
	///
	/// An article's header, an index entry and a social card all wear it.
	pub fn line(&self, created: Option<PrecisionDate>) -> Option<String> {
		let line = self.parts(created).join(Self::BEFORE_DATE);
		(!line.is_empty()).then(|| line.to_uppercase())
	}
}

#[cfg(feature = "scene")]
impl Credits {
	/// Who the document at `root` credits, nobody where it declares no
	/// [`DocMeta`].
	///
	/// # Errors
	/// As [`ActorQuery::credits`].
	pub fn of(world: &mut World, root: Entity) -> Result<Self> {
		let meta = world.get::<DocMeta>(root).cloned().unwrap_or_default();
		world.with_state::<ActorQuery, _>(|actors| actors.credits(root, &meta))
	}
}

/// Finds the [`Actor`]s a package describes, off its record alone.
#[cfg(feature = "scene")]
#[derive(SystemParam)]
pub struct ActorQuery<'w, 's> {
	linked: LinkedPackageQuery<'w, 's>,
	types: Res<'w, AppTypeRegistry>,
}

#[cfg(feature = "scene")]
impl ActorQuery<'_, '_> {
	/// The actor the document at `path` describes, in the package linked at
	/// or above `entity`.
	///
	/// # Errors
	/// Errors where no package is linked, and where `path` names no document
	/// of it or one describing nobody.
	pub fn get(&self, entity: Entity, path: &DocPath) -> Result<ListedActor> {
		self.find(entity, path)?.ok_or_else(|| {
			bevyhow!(
				"`{path}` describes nobody: an actor's document \
					 declares what they are, ie `[Actor]` with \
					 `kind = \"person\"`"
			)
		})
	}

	/// [`get`](Self::get), `None` where the document describes nobody.
	///
	/// # Errors
	/// Errors where no package is linked, and where `path` names no document
	/// of it.
	pub fn find(
		&self,
		entity: Entity,
		path: &DocPath,
	) -> Result<Option<ListedActor>> {
		let (owner, document) = self.linked.get(entity)?.locate(path)?;
		let (document, _) = owner.package().scene(&document)?;
		let scene =
			owner.package().files().scene(&document).ok_or_else(|| {
				bevyhow!("`{document}` names no document of the package")
			})?;
		FrontmatterMirror::new(
			document.clone(),
			&scene.meta,
			&self.types.read(),
		)?
		.xref()
		.xmap(ListedActor::read)
		.xok()
	}

	/// Who `meta` credits, the metadata of a document of the package linked
	/// at or above `entity`. One naming no author needs no package.
	///
	/// # Errors
	/// Errors where an author is no actor of the package.
	pub fn credits(&self, entity: Entity, meta: &DocMeta) -> Result<Credits> {
		Credits {
			authors: meta
				.authors
				.iter()
				.map(|author| self.get(entity, author))
				.collect::<Result<_>>()?,
			byline: meta.byline.clone(),
		}
		.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// The line joins whatever is credited, so a page with only one half
	/// wears no dangling separator, and an actor named by no title goes by
	/// their file's name.
	#[beet_core::test]
	fn joins_the_credit_line() {
		let actor = |path: FwdPath, title: Option<&str>| ListedActor {
			path,
			actor: Actor::PERSON,
			meta: DocMeta {
				title: title.map(String::from),
				..default()
			},
			identity: None,
		};
		let credits = Credits {
			authors: vec![
				actor(fwd_path!("actors/lover.md"), Some("Beet Lover")),
				actor(fwd_path!("actors/ada-lovelace.md"), None),
			],
			byline: Some("Grace Hopper".into()),
		};
		let created = PrecisionDate::parse("2025-07-11").ok();
		credits
			.line(created)
			.unwrap()
			.xpect_eq("BEET LOVER, ADA LOVELACE, GRACE HOPPER · 11 JULY 2025");
		Credits::default()
			.line(created)
			.unwrap()
			.xpect_eq("11 JULY 2025");
		credits
			.line(None)
			.unwrap()
			.xpect_eq("BEET LOVER, ADA LOVELACE, GRACE HOPPER");
		Credits::default().line(None).xpect_none();
	}
}
