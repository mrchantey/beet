//! Resolving a secrets document by label or by path.

use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// Resolves the document a verb names (`--document=<label or path>`) into
/// a [`SecretsHandle`]: a declared `<Secrets>` by label, with the store it
/// reads ([`StoreRefQuery`], else the package store); or an undeclared file
/// by path or store uri. Omitted, it is the one declared document, an error
/// naming the labels when several are declared, or the undeclared
/// `secrets.toml` beside the entry when none is.
#[derive(SystemParam)]
pub struct SecretsQuery<'w, 's> {
	declared: Query<'w, 's, (Entity, &'static Secrets)>,
	stores: Query<'w, 's, &'static BlobStore>,
	store_refs: StoreRefQuery<'w, 's, BlobStore>,
	package_store: Query<'w, 's, &'static BlobStore, With<PackageStore>>,
}

/// What `--document` names: the default, a declared label, or a file by
/// path or uri.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentSelector {
	/// No `--document`: the one declared document, or the conventional file.
	Default,
	/// A `<Secrets label>`.
	Label(SmolStr),
	/// An undeclared file: a filesystem path (`~/personal.toml`,
	/// `dir/x.toml`) or a store uri ending in the file
	/// (`s3://bucket/secrets/x.toml`).
	Path(String),
}

impl DocumentSelector {
	/// A value is a path when it has an extension dot, a `/`, or names a
	/// scheme; anything else is a label, so a label carries none of the
	/// three. `None` is the default.
	pub fn parse(value: Option<&str>) -> Self {
		let Some(value) =
			value.map(str::trim).filter(|value| !value.is_empty())
		else {
			return Self::Default;
		};
		match value.contains(['.', '/', ':']) {
			true => Self::Path(value.to_string()),
			false => Self::Label(SmolStr::new(value)),
		}
	}
}

impl SecretsQuery<'_, '_> {
	/// The document `selector` names from `caller`'s position.
	pub fn resolve(
		&self,
		caller: Entity,
		selector: Option<&str>,
	) -> Result<SecretsHandle> {
		match DocumentSelector::parse(selector) {
			DocumentSelector::Default => self.resolve_default(caller),
			DocumentSelector::Label(label) => self.resolve_label(&label),
			DocumentSelector::Path(path) => SecretsHandle::from_uri(&path),
		}
	}

	/// The entry's own document, where its humans are listed and what every
	/// verb takes with no `--document`: the declaration labelled
	/// [`Secrets::DEFAULT_LABEL`], else the sole declared one, an error
	/// naming the labels when several are declared and none is `secrets`,
	/// or the undeclared conventional file in `caller`'s entry store when
	/// none is. An export copies its recipients from here.
	pub fn resolve_default(&self, caller: Entity) -> Result<SecretsHandle> {
		if let Ok(entry) = self.resolve_label(Secrets::DEFAULT_LABEL) {
			return Ok(entry);
		}
		let mut declared = self.declared.iter();
		match (declared.next(), declared.next()) {
			(Some((entity, secrets)), None) => self.handle(entity, secrets),
			(Some(_), Some(_)) => bevybail!(
				"several documents are declared ({}) and none is `{}`: name \
				one with `--document=<label>`",
				self.labels(),
				Secrets::DEFAULT_LABEL
			),
			(None, _) => SecretsHandle::new(
				self.entry_store(caller, None)?,
				Secrets::DEFAULT_PATH.as_str(),
			)?
			.with_label(Secrets::DEFAULT_LABEL)
			.xok(),
		}
	}

	/// The declared document labelled `label`, an error naming the declared
	/// labels otherwise.
	pub fn resolve_label(&self, label: &str) -> Result<SecretsHandle> {
		self.declared
			.iter()
			.find(|(_, secrets)| secrets.label == label)
			.map(|(entity, secrets)| self.handle(entity, secrets))
			.unwrap_or_else(|| {
				bevybail!(
					"no `<Secrets label=\"{label}\">` is declared{}; a file is \
					named by its path instead, ie `--document=dir/{label}.toml`",
					match self.declared.is_empty() {
						true => String::new(),
						false => format!(" (declared: {})", self.labels()),
					}
				)
			})
	}

	/// Every declared document, resolved, with its label; one that fails to
	/// resolve reports why in its place, so `check` can list it.
	pub fn declared(&self) -> Vec<(SmolStr, Result<SecretsHandle>)> {
		self.declared
			.iter()
			.map(|(entity, secrets)| {
				(secrets.label.clone(), self.handle(entity, secrets))
			})
			.collect()
	}

	/// The handle of the declaration on `entity`.
	pub fn handle_of(&self, entity: Entity) -> Result<SecretsHandle> {
		let (entity, secrets) = self.declared.get(entity)?;
		self.handle(entity, secrets)
	}

	/// The declared labels, for a message.
	fn labels(&self) -> String {
		self.declared
			.iter()
			.map(|(_, secrets)| format!("`{}`", secrets.label))
			.collect::<Vec<_>>()
			.join(", ")
	}

	/// The handle of a declared document.
	fn handle(
		&self,
		entity: Entity,
		secrets: &Secrets,
	) -> Result<SecretsHandle> {
		SecretsHandle::in_store(
			self.entry_store(entity, Some(&secrets.label))?,
			secrets,
		)
	}

	/// The store a relative document path resolves in: the one `entity`
	/// reads ([`StoreRefQuery`]), else the package store wherever it sits.
	/// `label` names the declaration asking, for the error of a
	/// [`StoreRef`] whose target holds no store.
	pub fn entry_store(
		&self,
		entity: Entity,
		label: Option<&str>,
	) -> Result<BlobStore> {
		match self.store_refs.source(entity) {
			Some(StoreSource::Named(target)) => {
				self.stores.get(target).cloned().map_err(|_| {
					bevyhow!(
						"{} names store entity {target} which carries no \
						`BlobStore`: give the declaration a store provider, ie \
						`<FsStore/>`",
						match label {
							Some(label) => format!("document `{label}`"),
							None => format!("entity {entity}"),
						}
					)
				})
			}
			Some(StoreSource::Held(holder)) => {
				self.stores.get(holder).cloned()?.xok()
			}
			None => self.package_store.single().cloned().map_err(|_| {
				bevyhow!(
					"no store to resolve a document path in: entity {entity} \
					reads no `BlobStore` and the world has no package store"
				)
			}),
		}
	}
}

impl SecretsHandle {
	/// The document `selector` names from `caller`'s position, the
	/// resolution every document verb starts from.
	pub async fn resolve(
		caller: &AsyncEntity,
		selector: Option<&str>,
	) -> Result<Self> {
		let selector = selector.map(SmolStr::new);
		caller
			.with_state::<SecretsQuery, _>(move |entity, query| {
				query.resolve(entity, selector.as_deref())
			})
			.await?
	}

	/// Every declared document, see [`SecretsQuery::declared`].
	pub async fn declared(
		caller: &AsyncEntity,
	) -> Result<Vec<(SmolStr, Result<Self>)>> {
		caller
			.with_state::<SecretsQuery, _>(|_, query| query.declared())
			.await
	}

	/// The document the `<Secrets>` on `entity` declares, its `StoreRef`
	/// target's store awaited through the command queue where it lands.
	pub async fn of_declaration(entity: &AsyncEntity) -> Result<Self> {
		let target = entity
			.with_state::<StoreRefQuery<BlobStore>, _>(|entity, query| {
				query.source(entity)
			})
			.await?;
		let Some(StoreSource::Named(target)) = target else {
			return entity
				.with_state::<SecretsQuery, _>(|entity, query| {
					query.handle_of(entity)
				})
				.await?;
		};
		let secrets = entity.get::<Secrets, _>(Clone::clone).await?;
		let store =
			StoreRef::resolve::<BlobStore>(entity.world(), target).await?;
		Self::in_store(store, &secrets)
	}

	/// The handle a declaration means in `store`: the path within it, or
	/// one climbing above it with a leading `..`, re-rooted through
	/// [`BlobStore::rebase_at`] (a filesystem store re-roots, a bucket
	/// refuses).
	pub fn in_store(store: BlobStore, secrets: &Secrets) -> Result<Self> {
		let path = &secrets.path;
		let (store, path) = match path.first_segment() == Some("..") {
			// re-root at the file's folder; the file is then at its root
			true => {
				let folder = path.parent().unwrap_or_default();
				let file = path.file_name().unwrap_or_default();
				let (store, _) =
					store.rebase_at(file, folder.as_str()).map_err(|err| {
						bevyhow!("document `{}`: {err}", secrets.label)
					})?;
				(store, file.to_string())
			}
			false => (store, path.to_string()),
		};
		Self::new(store, path)?
			.with_label(secrets.label.clone())
			.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// An entry root carrying the package store, declaring documents: the shape
	/// a deploy entry has.
	fn world_with_documents() -> (World, Entity) {
		let mut world = StorePlugin.into_world();
		// a declaration with no store provider on it
		let storeless = world.spawn_empty().id();
		let root = world
			.spawn((BlobStore::temp(), PackageStore, children![
				Secrets::new("infra/secrets/mail.toml").with_label("mail-prod"),
				(
					Secrets::new("secrets.toml").with_label("cold"),
					StoreRef(storeless)
				),
			]))
			.id();
		world.flush();
		(world, root)
	}

	#[beet_core::test]
	fn resolves_labels() {
		let (mut world, root) = world_with_documents();
		world.with_state::<SecretsQuery, _>(|query| {
			let mail = query.resolve(root, Some("mail-prod")).unwrap();
			mail.path.as_str().xpect_eq("infra/secrets/mail.toml");
			mail.label.clone().unwrap().as_str().xpect_eq("mail-prod");
			mail.describe()
				.xpect_eq("`mail-prod` (infra/secrets/mail.toml)");
			// several declared and none `secrets`: the default needs a label
			query
				.resolve(root, None)
				.unwrap_err()
				.to_string()
				.xpect_contains("`mail-prod`")
				.xpect_contains("`cold`");
			query
				.resolve(root, Some("nope"))
				.unwrap_err()
				.to_string()
				.xpect_contains("`mail-prod`");
			// a `StoreRef` to an entity carrying no store
			query
				.resolve(root, Some("cold"))
				.unwrap_err()
				.to_string()
				.xpect_contains("BlobStore");
			query.declared().len().xpect_eq(2);
		});
	}

	/// Among several declarations the one labelled `secrets` is the entry's
	/// own, and the default: the humans are listed there.
	#[beet_core::test]
	fn the_secrets_label_is_the_default_among_several() {
		let (mut world, root) = world_with_documents();
		world.spawn((Secrets::default(), ChildOf(root)));
		world.flush();
		world.with_state::<SecretsQuery, _>(|query| {
			query
				.resolve(root, None)
				.unwrap()
				.describe()
				.xpect_eq("`secrets` (secrets.toml)");
		});
	}

	/// A declared path climbs above a filesystem store with `..` (an entry in
	/// a subdirectory naming the source directory's document) and a bucket refuses it.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	fn a_path_may_climb_above_a_filesystem_store() {
		let root = TempDir::new_ws().unwrap();
		fs_ext::create_dir_all(root.join("site")).unwrap();
		fs_ext::write(root.join("secrets.toml"), "").unwrap();
		let above = Secrets::new("../secrets.toml").with_label("package");
		let handle = SecretsHandle::in_store(
			BlobStore::new(FsStore::new(root.join("site"))),
			&above,
		)
		.unwrap();
		handle.path.as_str().xpect_eq("secrets.toml");
		handle.describe().xpect_eq("`package` (secrets.toml)");
		handle
			.store
			.base_dir()
			.unwrap()
			.xpect_eq(root.path().clone());
		SecretsHandle::in_store(BlobStore::temp(), &above)
			.unwrap_err()
			.to_string()
			.xpect_contains("above the store");
		// a plain path is the same document as before
		SecretsHandle::in_store(
			BlobStore::temp(),
			&Secrets::new("infra/x.toml"),
		)
		.unwrap()
		.path
		.as_str()
		.xpect_eq("infra/x.toml");
	}

	#[beet_core::test]
	fn the_default_is_the_lone_declaration_or_the_conventional_file() {
		let mut world = StorePlugin.into_world();
		let root = world.spawn((BlobStore::temp(), PackageStore)).id();
		world.flush();
		world.with_state::<SecretsQuery, _>(|query| {
			let handle = query.resolve(root, None).unwrap();
			handle.path.as_str().xpect_eq("secrets.toml");
			handle.label.unwrap().as_str().xpect_eq("secrets");
		});
		world.spawn((Secrets::new("x.json").with_label("only"), ChildOf(root)));
		world.flush();
		world.with_state::<SecretsQuery, _>(|query| {
			query
				.resolve(root, None)
				.unwrap()
				.path
				.as_str()
				.xpect_eq("x.json");
		});
	}

	#[beet_core::test]
	fn selector_tells_labels_from_paths() {
		DocumentSelector::parse(None).xpect_eq(DocumentSelector::Default);
		DocumentSelector::parse(Some("")).xpect_eq(DocumentSelector::Default);
		DocumentSelector::parse(Some("mail-prod"))
			.xpect_eq(DocumentSelector::Label("mail-prod".into()));
		DocumentSelector::parse(Some("secrets.toml"))
			.xpect_eq(DocumentSelector::Path("secrets.toml".into()));
		DocumentSelector::parse(Some("~/p.toml"))
			.xpect_eq(DocumentSelector::Path("~/p.toml".into()));
	}
}
