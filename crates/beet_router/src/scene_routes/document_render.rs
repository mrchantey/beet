//! [`DocumentRender`], one document of a package rendered once, in process.
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;
use core::time::Duration;

/// Renders one document of a package once, in process: built [`Inert`]
/// beneath its parent, reading what applies there and at its scope, its
/// actions baked into its timeline where the `vector` feature draws one, else
/// never run, rendered as each request accepts and released.
/// `beet render --document` answers with it, and a derivation drawing a
/// document writes what it answers, ie
/// [`AnimatedSvgDerivation`](crate::prelude::AnimatedSvgDerivation), or
/// several renders of one bake, ie a sound and its cues. Work a render cannot
/// do in one world access, ie a video drawn a frame at a time, is given the
/// built document instead ([`Self::build_then`]).
#[derive(Debug, Clone)]
pub struct DocumentRender {
	/// The document rendered.
	document: DocPath,
	/// What it is built beneath, ie a package's root.
	parent: Option<Entity>,
	/// What applies to it beside its parent's ancestry, ie the router a site
	/// declares its theme at.
	scope: Option<Entity>,
}

/// A document a [`DocumentRender`] built, settled and baked, held until
/// released ([`DocumentRender::build_then`]).
#[derive(Debug, Clone)]
pub struct BuiltDocument {
	/// Where it was built, holding its timeline where it was baked.
	pub site: Entity,
	/// Every document built, its package and path, the one rendered first.
	pub documents: Vec<(PackageKey, FwdPath)>,
}

/// What a [`DocumentRender`] answered and every document it built.
#[derive(Debug, Clone)]
pub struct RenderedDocument {
	/// A render for each request, in the order given.
	pub media: Vec<MediaBytes>,
	/// Every document built, its package and path, the one rendered first.
	pub documents: Vec<(PackageKey, FwdPath)>,
}

impl BuiltDocument {
	/// A derivation's provenance: every document of the package the built
	/// one is in, read from `store`.
	///
	/// # Errors
	/// Errors where one cannot be read from `store`.
	pub async fn provenance(
		&self,
		store: &BlobStore,
	) -> Result<Vec<ProvenanceSource>> {
		provenance(&self.documents, store).await
	}
}

impl RenderedDocument {
	/// A derivation's provenance: every document of the package the
	/// rendered one is in, read from `store`.
	///
	/// # Errors
	/// Errors where one cannot be read from `store`.
	pub async fn provenance(
		&self,
		store: &BlobStore,
	) -> Result<Vec<ProvenanceSource>> {
		provenance(&self.documents, store).await
	}
}

/// Every document of the package the first of `documents` is in, read from
/// `store`, so editing the document or a part it instances makes what was
/// derived from it stale.
async fn provenance(
	documents: &[(PackageKey, FwdPath)],
	store: &BlobStore,
) -> Result<Vec<ProvenanceSource>> {
	let package = documents.first().map(|(package, _)| package);
	let mut read = Vec::new();
	for (_, path) in documents.iter().filter(|(of, _)| Some(of) == package) {
		read.push(ProvenanceSource::file(
			path.clone(),
			&store.get(path).await?,
		));
	}
	read.xok()
}

impl DocumentRender {
	/// How long a document has to load.
	pub const DEADLINE: Duration = Duration::from_secs(30);

	/// Renders `document`, given a parent or a scope to read its package
	/// and what applies to it from.
	pub fn new(document: DocPath) -> Self {
		Self {
			document,
			parent: None,
			scope: None,
		}
	}

	/// This render building the document beneath `parent`.
	pub fn with_parent(mut self, parent: Entity) -> Self {
		self.parent = Some(parent);
		self
	}

	/// This render reading what applies at `scope` too, the document never
	/// beneath it, so it may be an action the document's runs must not stop.
	pub fn with_scope(mut self, scope: Entity) -> Self {
		self.scope = Some(scope);
		self
	}

	/// The document built, rendered as each of `requests` accepts, then
	/// released.
	///
	/// # Errors
	/// Errors where it is given neither a parent nor a scope, the document
	/// does not load within [`Self::DEADLINE`], its actions cannot be baked,
	/// or no renderer answers, a refusal keeping its status, ie a picture's
	/// `406`.
	pub async fn render(
		&self,
		world: &AsyncWorld,
		requests: impl IntoIterator<Item = RequestParts>,
	) -> Result<RenderedDocument> {
		let requests = requests.into_iter().collect::<Vec<_>>();
		self.build_then(world, async |built| {
			let site = built.site;
			let media = world
				.with(move |world: &mut World| -> Result<Vec<MediaBytes>> {
					requests
						.iter()
						.map(|parts| {
							DocRenderers::render(world, site, parts)
								.map_err(HttpError::from)?
								.xok()
						})
						.collect()
				})
				.await?;
			RenderedDocument {
				media,
				documents: built.documents,
			}
			.xok()
		})
		.await
	}

	/// The document built, settled and its actions baked, given to `func`,
	/// then released whatever `func` answers, for work a render cannot do in
	/// one world access, ie a video drawing a frame at a time.
	///
	/// # Errors
	/// Errors as [`Self::render`] does before rendering, or as `func` does.
	pub async fn build_then<O>(
		&self,
		world: &AsyncWorld,
		func: impl AsyncFnOnce(BuiltDocument) -> Result<O>,
	) -> Result<O> {
		if self.parent.is_none() && self.scope.is_none() {
			bevybail!(
				"`{}` is rendered with no parent or scope to read its package \
				 from",
				self.document
			);
		}
		let (document, parent, scope) =
			(self.document.clone(), self.parent, self.scope);
		let site = world
			.with(move |world: &mut World| {
				// inert, so its load runs none of its verbs and its bake is
				// their first run, whatever it is built beneath
				let mut site = world.spawn(Inert);
				if let Some(parent) = parent {
					site.insert(ChildOf(parent));
				}
				if let Some(scope) = scope {
					site.insert(ScopeOf(scope));
				}
				// last, since it binds to its package as it lands
				site.insert(Instance::new(document)).id()
			})
			.await;
		let built = match self.build_site(world, site).await {
			Ok(built) => func(built).await,
			Err(err) => Err(err),
		};
		world
			.with(move |world: &mut World| {
				if let Ok(entity) = world.get_entity_mut(site) {
					entity.despawn();
				}
			})
			.await;
		built
	}

	/// The document loading at `site`, settled and baked.
	async fn build_site(
		&self,
		world: &AsyncWorld,
		site: Entity,
	) -> Result<BuiltDocument> {
		TemplatePending::settle_before(world, Self::DEADLINE).await?;
		let (documents, failed) = world
			.with(move |world: &mut World| {
				let failed = world
					.get::<TemplateError>(site)
					.map(|failed| failed.error.to_string());
				(Self::documents(world, site), failed)
			})
			.await;
		if let Some(error) = failed {
			bevybail!("`{}` did not load: {error}", self.document);
		}
		if documents.is_empty() {
			bevybail!("`{}` did not load, see the log for why", self.document);
		}
		// its actions baked, so a picture is of the timeline they make
		#[cfg(feature = "vector")]
		beet_vector::prelude::TimelineBaker::default()
			.bake_at(world, site)
			.await?;
		// the tree is extended once, whatever is rendered, ie a chart drawn
		world
			.with(|world: &mut World| {
				let _ = world.try_run_schedule(PostParseTree);
			})
			.await;
		BuiltDocument { site, documents }.xok()
	}

	/// Every document activated at or beneath `site`, depth first, each
	/// once.
	fn documents(
		world: &mut World,
		site: Entity,
	) -> Vec<(PackageKey, FwdPath)> {
		world.with_state::<(Query<&Children>, Query<&Activation>), _>(
			|(children, activations)| {
				let mut documents = Vec::new();
				for activation in [site]
					.into_iter()
					.chain(children.iter_descendants_depth_first(site))
					.filter_map(|entity| activations.get(entity).ok())
				{
					let document =
						(activation.package.clone(), activation.path.clone());
					if !documents.contains(&document) {
						documents.push(document);
					}
				}
				documents
			},
		)
	}
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use crate::launch::test_package;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;

	/// What a document's tree is extended with once parsed is rendered, as
	/// it is on a page.
	#[beet_core::test]
	async fn renders_the_extended_tree() {
		let mut world = (
			AsyncPlugin,
			BsxDefaultsPlugin,
			RouterPlugin,
			|app: &mut App| {
				app.add_systems(
					PostParseTree,
					|added: Query<(Entity, &Element), Added<Element>>,
					 mut commands: Commands| {
						for (entity, _) in added
							.iter()
							.filter(|(_, element)| element.tag() == "figure")
						{
							commands
								.spawn((Value::str("drawn"), ChildOf(entity)));
						}
					},
				);
			},
		)
			.into_world();
		let (store, linked) = test_package::link_files(&mut world, &[(
			"figure.bsx",
			"<figure></figure>",
		)])
		.await;
		let root = world.spawn((store, linked)).flush();
		let request = Request::get("/")
			.with_header::<header::Accept>(vec![MediaType::Html]);
		world
			.run_async_local_then(async move |world| {
				DocumentRender::new(DocPath::parse("figure.bsx").unwrap())
					.with_parent(root)
					.render(&world, [request.parts().clone()])
					.await
			})
			.await
			.unwrap()
			.media
			.remove(0)
			.as_utf8()
			.unwrap()
			.xpect_contains("<figure>drawn</figure>");
	}
}
