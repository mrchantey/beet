//! `<StandardSite/>`: a url space publishing its folders as standard.site
//! publications.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// A [`Router`]'s url space published as standard.site records: every folder
/// whose index declares a [`StandardSitePub`] is a publication, and the
/// derived [`StandardSiteIndex`] remembers where each record of each went.
///
/// ```html
/// <StandardSite/>
/// ```
///
/// Declared once at the root of its [`Router`]'s url space, beside
/// `<Sitemap/>`, since the well-known routes it serves root where it sits.
/// The publications are found where their folders declare them, on the
/// routes serving their index documents, so the declaration names none.
///
/// The declaration is its own producing action: its [`Derivation`] is the
/// [`StandardSiteIndex`] at [`index`](Self::index), written by `publish`
/// alone, which this action rebuilds by listing each publication's public
/// repo. The served side reads that file and never a public repo: see
/// [`StandardSiteIndex`] for what it serves.
///
/// In `rsx!` its [`index`](Self::index) is a literal checked as the code
/// builds:
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_router::prelude::*;
/// let _ = rsx! { <StandardSite index="derived/standard-site.json"/> };
/// ```
///
/// ```compile_fail
/// # use beet_core::prelude::*;
/// # use beet_router::prelude::*;
/// let _ = rsx! { <StandardSite index="../standard-site.json"/> };
/// ```
///
/// [`Router`]: crate::prelude::Router
#[action]
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default, DerivedOutput)]
pub async fn StandardSite(
	/// The derived index's path in the store the declaration resolves by
	/// ancestry, the package store's `derived/` in a site.
	#[field(no_clone, default = StandardSite::INDEX)]
	index: FwdPath,
	cx: ActionContext<BlobStore>,
) -> Result<EntityBody> {
	let entity = cx.id();
	let (publications, indexes, package, derivation) = cx
		.world()
		.with(move |world: &mut World| -> Result<_> {
			let derivation =
				world.get::<Derivation>(entity).cloned().ok_or_else(|| {
					bevyhow!("`<StandardSite>` has no derivation")
				})?;
			let package = world
				.get_resource::<RuntimeConfig>()
				.cloned()
				.unwrap_or_default();
			let publications = world
				.with_state::<FolderPublicationQuery, _>(|query| {
					query.all(entity)
				})?
				.into_iter()
				.map(|(_, publication)| {
					let pds = StandardSite::account_pds(world, &publication)?;
					(publication, pds).xok()
				})
				.collect::<Result<Vec<_>>>()?;
			let indexes = world
				.with_state::<FolderPublicationQuery, _>(|query| {
					query.indexes_of(entity)
				})?
				.into_iter()
				.map(|(path, _)| path)
				.collect::<Vec<_>>();
			(publications, indexes, package, derivation).xok()
		})
		.await?;
	let previous = StandardSite::previous(&derivation, &cx.input).await?;
	let index = StandardSiteIndex::from_repos(
		&publications,
		&indexes,
		&package,
		&previous,
	)
	.await?;
	// no sources: the index is a copy of the public repos, which the probe
	// compares against, see `StandardSiteIndex`
	EntityBody::default()
		.with_typed(&index)?
		.with_typed(&Provenance::new([]))
}

impl StandardSite {
	/// The index's default path, beside the site's other derived files.
	pub const INDEX: FwdPath = fwd_path!("derived/standard-site.json");
	/// The verb that alone writes the index.
	pub const WRITTEN_BY: &str = "publish";
	/// The well-known path a publication at the root of a site serves its
	/// uri from, a publication at a path appending it.
	const WELL_KNOWN: FwdPath =
		fwd_path!(".well-known/site.standard.publication");

	/// The `path` a standard site document of the page at route `page`
	/// carries within the publication of the folder at route `publication`,
	/// ie `/full-stack-bevy` for `blog/full-stack-bevy` in `blog`, and
	/// `/blog/full-stack-bevy` in a publication of the whole site. `None` for
	/// a page outside the folder.
	pub fn document_path(
		publication: &FwdPath,
		page: &FwdPath,
	) -> Option<SmolStr> {
		page.strip_prefix(publication)
			.map(|relative| format!("/{relative}").into())
	}

	/// The route path of the page whose document carries `path` in the
	/// publication of the folder at route `publication`, the inverse of
	/// [`document_path`](Self::document_path).
	pub fn page_route(publication: &FwdPath, path: &str) -> Result<FwdPath> {
		publication
			.join(&FwdPath::new(path.trim_start_matches('/'))?)
			.xok()
	}

	/// The index `store` holds at `derivation`, the empty one before the
	/// first publish: what a rebuilt index carries each document's former
	/// routes over from.
	pub async fn previous(
		derivation: &Derivation,
		store: &BlobStore,
	) -> Result<StandardSiteIndex> {
		derivation
			.read(store)
			.await?
			.map(|body| body.get_typed::<StandardSiteIndex>())
			.transpose()?
			.unwrap_or_default()
			.xok()
	}

	/// The route path of the well-known file naming the publication of the
	/// folder at route `publication`, ie
	/// `.well-known/site.standard.publication/blog`, the bare well-known path
	/// for a publication of the whole site.
	pub fn well_known_path(publication: &FwdPath) -> FwdPath {
		Self::WELL_KNOWN.join(publication)
	}

	/// The [`Derivation`] declaring the index, which `publish` alone writes.
	pub fn derivation(&self) -> Derivation {
		Derivation::new(self.index.clone()).with_written_by(Self::WRITTEN_BY)
	}

	/// The public repo of the account `publication` names by handle or did.
	///
	/// # Errors
	/// Errors when no `<AtprotoAccount/>` is that account, or it has no PDS.
	pub fn account_pds(
		world: &mut World,
		publication: &FolderPublication,
	) -> Result<Pds> {
		let account = &publication.declaration.account;
		let entity = world
			.with_state::<AtprotoAccountQuery, _>(|accounts| {
				accounts.by_handle(account).map(|(entity, ..)| entity)
			})
			.map_err(|err| {
				bevyhow!(
					"the publication at '{}' names its account `{account}`: \
					 {err}",
					publication.path
				)
			})?;
		PdsQuery::resolve(world, entity)
	}
}

/// The index's output folder is the folder holding it, the index itself the
/// manifest, listing nothing beside it.
impl DerivedOutput for StandardSite {
	fn derived_folder(&self) -> Result<DerivedFolder> {
		DerivedFolder::new(
			self.index.parent().unwrap_or_default(),
			self.index.clone(),
		)
	}
}

impl TypeInstaller for StandardSite {
	/// Registers the declaration, the reference naming it, the folder
	/// declaration it finds publications by, and the observer declaring and
	/// loading its index.
	fn install(app: &mut App) {
		app.register_type::<Self>()
			.register_type::<StandardSitePub>()
			.register_type::<StandardSiteRef>()
			.add_observer(declare_index);
	}
}

/// Names a [`StandardSite`] declared elsewhere in the document, so a publish
/// step outside the served router reaches it:
/// `{StandardSiteRef($entity:standard_site)}` beside a
/// `<StandardSite bx:ref="standard_site"/>`, on the step or an ancestor.
#[derive(
	Debug, Clone, Copy, PartialEq, Eq, Component, Reflect, MapEntities,
)]
#[reflect(Component, MapEntities)]
pub struct StandardSiteRef(#[entities] pub Entity);

/// The publications declared in a url space: each route carrying a
/// [`StandardSitePub`], named and described by the [`DocMeta`] beside it.
#[derive(SystemParam)]
pub(crate) struct FolderPublicationQuery<'w, 's> {
	trees: AncestorQuery<'w, 's, &'static RouteTree>,
	declarations:
		Query<'w, 's, (&'static StandardSitePub, Option<&'static DocMeta>)>,
	pages: Query<
		'w,
		's,
		(
			&'static ScenePage,
			Option<&'static DocMeta>,
			Option<&'static RouteMeta>,
		),
	>,
}

impl FolderPublicationQuery<'_, '_> {
	/// Every publication declared in the url space `entity` belongs to, with
	/// the route declaring it, ordered by path.
	///
	/// # Errors
	/// Errors when `entity` is in no [`RouteTree`], or a declaring index has
	/// no title.
	pub fn all(
		&self,
		entity: Entity,
	) -> Result<Vec<(Entity, FolderPublication)>> {
		self.in_tree(self.trees.get(entity)?)
	}

	/// Every publication declared in `tree`, with the route declaring it,
	/// ordered by path.
	///
	/// # Errors
	/// Errors when a declaring index has no title.
	pub fn in_tree(
		&self,
		tree: &RouteTree,
	) -> Result<Vec<(Entity, FolderPublication)>> {
		let mut publications = tree
			.flatten_nodes()
			.into_iter()
			.filter_map(|node| {
				let (declaration, meta) =
					self.declarations.get(node.entity).ok()?;
				FolderPublication::new(
					node.path.annotated_path().clone(),
					declaration.clone(),
					&meta.cloned().unwrap_or_default(),
				)
				.map(|publication| (node.entity, publication))
				.xmap(Some)
			})
			.collect::<Result<Vec<_>>>()?;
		publications.sort_by(|left, right| left.1.path.cmp(&right.1.path));
		publications.xok()
	}

	/// [`indexes`](Self::indexes) in the url space `entity` belongs to.
	///
	/// # Errors
	/// Errors when `entity` is in no [`RouteTree`].
	pub fn indexes_of(
		&self,
		entity: Entity,
	) -> Result<Vec<(FwdPath, DocMeta)>> {
		self.indexes(self.trees.get(entity)?).xok()
	}

	/// The route path and metadata of each listed folder index in `tree`
	/// inside a publication, each of which is announced: a public page served
	/// off an `index` document ([`ScenePage::is_folder_index`]) at or beneath
	/// a folder declaring one, the declaring index included, in tree order.
	/// An unlisted or draft index is advertised nowhere, so announced never.
	pub fn indexes(&self, tree: &RouteTree) -> Vec<(FwdPath, DocMeta)> {
		let folders = tree
			.flatten_nodes()
			.into_iter()
			.filter(|node| self.declarations.contains(node.entity))
			.map(|node| node.path.annotated_path().clone())
			.collect::<Vec<_>>();
		tree.flatten_nodes()
			.into_iter()
			.filter_map(|node| {
				let (page, meta, route_meta) =
					self.pages.get(node.entity).ok()?;
				let path = node.path.annotated_path();
				(page.is_folder_index()
					&& route_meta.is_none_or(RouteMeta::is_listed)
					&& folders
						.iter()
						.any(|folder| path.strip_prefix(folder).is_some()))
				.then(|| (path.clone(), meta.cloned().unwrap_or_default()))
			})
			.collect()
	}
}

/// Observer: land the [`Derivation`] a [`StandardSite`] declares, then load
/// its index from the store it resolves by ancestry, the build's [`Ready`]
/// waiting on the load so a request never meets a site still reading it.
fn declare_index(
	ev: On<Insert<StandardSite>>,
	sites: Query<&StandardSite>,
	build_root: Option<Res<TemplateBuildRoot>>,
	mut commands: Commands,
) -> Result {
	let entity = ev.entity;
	let derivation = sites.get(entity)?.derivation();
	let root = build_root.map(|root| **root);
	commands.entity(entity).insert(derivation);
	commands.queue(move |world: &mut World| {
		let guard = TemplatePending::park_on(
			world,
			root.unwrap_or(entity),
			PendingKind::Passive,
			"<StandardSite> index load",
		);
		let Ok(mut entity_mut) = world.get_entity_mut(entity) else {
			// despawned before the command ran: the dropped guard resolves
			// through the sweep
			return;
		};
		entity_mut.run_async_local(async move |site: AsyncEntity| {
			let loaded = StandardSiteIndex::load(&site).await;
			site.world()
				.with(move |world: &mut World| guard.resolve(world))
				.await;
			// reported, never fatal: the site serves without the index
			loaded.map_err(|err| err.with_severity(Severity::Error))
		});
	});
	Ok(())
}
