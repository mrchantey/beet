//! The render root: the entity a render walks, and the response a built page
//! answers a request with.
//!
//! [`PageRoot`] names the entity the [`DocRenderer`] walks, and a scene
//! route's [`PageRequest`] answers through [`LivePage::respond`], which
//! prepares, renders and releases it.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// On the rendered content entity: its [`PageRoot`] handle (often itself).
///
/// The source side of the one-to-one [`PageRoot`] relationship, the entity
/// whose tree the [`DocRenderer`] walks, and the boundary at which in-tree
/// traversal stops (see [`RouteQuery`]). A fixed or per-request route is
/// self-referential, the content being its own handle, hence
/// `allow_self_referential`. An ephemeral coordinator route instead points a
/// persistent handle at a separately spawned content entity (see
/// [`PageRoot::insert_rendered`]).
#[derive(Component)]
#[relationship(relationship_target = PageRoot, allow_self_referential)]
pub struct PageRootOf(pub Entity);

/// The handle of a render tree: names the content entity to walk and serialize.
///
/// The target side of the one-to-one relationship. [`PageRoot::rendered`] is
/// the content entity (the [`PageRootOf`] holder) the [`DocRenderer`] walks;
/// it equals the handle itself for self-referential roots. The ephemeral
/// entities to clean up after render live separately on [`DespawnAfterRender`],
/// since cleanup is *not* derived from tree membership: a shared fragment
/// can be slotted into a render without being owned by it.
#[derive(Component)]
#[relationship_target(relationship = PageRootOf)]
pub struct PageRoot {
	/// The content entity whose tree the [`DocRenderer`] walks (the one-to-one
	/// source), equal to the handle for self-referential roots.
	#[relationship]
	rendered: Entity,
}

/// Ephemeral entities despawned once their render root has been rendered, ie a
/// per-request page or a help/not-found tree.
#[derive(Default, Component)]
pub struct DespawnAfterRender(pub Vec<Entity>);

/// On a render root that answers with a status other than `200`, ie the
/// not-found page's `404`: the one fact [`LivePage::respond`] answers with and
/// the layout reads, so an error page claims no canonical url ([`RouteHead`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub struct PageStatus(pub StatusCode);

impl PageStatus {
	/// Whether the page reports a failure, ie a `4xx` or `5xx`, and so is no
	/// address worth indexing.
	pub fn is_error(&self) -> bool {
		self.0.is_client_error() || self.0.is_server_error()
	}
}

impl PageRoot {
	/// The entity whose tree the [`DocRenderer`] walks.
	pub fn rendered(&self) -> Entity { self.rendered }

	/// Marks `entity` as a self-referential render root, recording the
	/// ephemeral entities cleaned up after render in [`DespawnAfterRender`].
	///
	/// The common case: the entity is both handle and content. For an ephemeral
	/// coordinator that outlives the content it renders, see
	/// [`PageRoot::insert_rendered`].
	pub fn insert(entity: &mut EntityWorldMut, to_despawn: Vec<Entity>) {
		let id = entity.id();
		entity.insert((PageRootOf(id), DespawnAfterRender(to_despawn)));
	}

	/// Points render root `handle` at a separately spawned `rendered` content
	/// entity, recording the ephemerals cleaned up after render in `handle`'s
	/// [`DespawnAfterRender`].
	///
	/// The path for ephemeral coordinator routes, where a persistent handle (in
	/// the route tree) renders per-request content spawned elsewhere. The
	/// [`DocRenderer`] walks `rendered`, not `handle`. For the common
	/// self-referential case see [`PageRoot::insert`].
	pub fn insert_rendered(
		world: &mut World,
		handle: Entity,
		rendered: Entity,
		to_despawn: Vec<Entity>,
	) {
		world.entity_mut(rendered).insert(PageRootOf(handle));
		world
			.entity_mut(handle)
			.insert(DespawnAfterRender(to_despawn));
	}

	/// Carry onto `root`, a page built detached from `route`, what a widget in
	/// it resolves by self or ancestor lookup and would otherwise find by
	/// walking to the router: the route's [`BlobStore`], its package's files
	/// and the package its uses bind to, each where the route has it, and a
	/// [`ScopeAnchor`] at the route, so its theme and rules are the route's.
	pub(crate) fn carry(world: &mut World, route: Entity, root: Entity) {
		let (store, package, linked) =
			world.with_state::<(
				AncestorQuery<&BlobStore>,
				PackageFilesQuery,
				LinkedPackageQuery,
			), _>(|(stores, packages, linked)| {
				(
					stores.get(route).ok().cloned(),
					packages.get(route).ok(),
					linked.get(route).ok(),
				)
			});
		let mut root = world.entity_mut(root);
		root.insert(ScopeAnchor(route));
		if let Some(store) = store {
			root.insert(store);
		}
		if let Some(package) = package {
			root.insert(package);
		}
		if let Some(linked) = linked {
			root.insert(linked);
		}
	}
}

impl IntoResponseWithRequestParts<Self> for PageRequest {
	fn into_response_with_request_parts(
		self,
		caller: AsyncEntity,
		parts: RequestParts,
	) -> MaybeSendBoxedFuture<'static, Result<Response>> {
		Box::pin(async move { LivePage::respond(self.0, &caller, parts).await })
	}

	/// Every page renders through the render step, which reads the part of
	/// the page to render and the media ingest policy.
	fn params() -> ParamsDeclaration {
		ParamsDeclaration::new::<PageRequest, RenderParams>()
	}
}
