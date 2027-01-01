//! The render root: the entity a render walks, and the response a built page
//! answers a request with.
//!
//! [`PageRoot`] names the entity the [`DocRenderer`] walks, and a scene
//! route's [`PageRequest`] answers through [`LivePage::respond`], which
//! prepares, renders and releases it.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The root of a render tree: the entity whose tree the [`DocRenderer`]
/// walks and serializes, and the boundary at which in-tree traversal stops
/// (see [`RouteQuery`]).
///
/// The ephemeral entities to clean up after render live separately on
/// [`DespawnAfterRender`], since cleanup is *not* derived from tree
/// membership: a shared fragment can be slotted into a render without being
/// owned by it.
///
/// Every page is for somebody ([`PageCaller`]), and for anyone until its
/// request proves who.
#[derive(Debug, Default, Clone, Copy, Component)]
#[cfg_attr(feature = "json", require(PageCaller))]
pub struct PageRoot;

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
	/// Marks `entity` as a render root, recording the ephemeral entities
	/// cleaned up after render in [`DespawnAfterRender`].
	pub fn insert(entity: &mut EntityWorldMut, to_despawn: Vec<Entity>) {
		entity.insert((PageRoot, DespawnAfterRender(to_despawn)));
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
