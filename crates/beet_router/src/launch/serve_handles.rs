//! [`ServeHandles`]: each account's home package, hosted at `/@<handle>`.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Hosts the package each account names its home at `/@<handle>`: the
/// handle resolved to a did and its public repo ([`PdsDirectory`]), the
/// repo's [`HomeRecord`] read for the package, and that package's `latest`
/// release loaded anonymously from its records, pinned to the cid read,
/// onto a root of its own. Its router, its store and its cascade are its
/// own, so nothing the host declares reaches it, and a request below the
/// handle is answered by its router with the handle stripped,
/// `/@beetmania.beet.org/docs` its `/docs`.
///
/// Middleware on the host's router, so a handle shadows no route of the
/// host's and a request whose first segment has no `@` passes through to
/// them. Each handle's package loads on its first request and is held for
/// the rest ([`HostedHandles`]), and a handle naming no account, or an
/// account with no home or no release of it, answers `404`.
///
/// ```bsx
/// <Router {ServeHandles}>..</Router>
/// ```
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
#[require(HostedHandles)]
pub async fn ServeHandles(
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let caller = cx.caller.clone();
	let (mut request, next) = cx.take();
	let Some(handle) = request
		.path()
		.first()
		.and_then(|segment| segment.strip_prefix('@'))
		.map(SmolStr::from)
	else {
		return next.call(request).await;
	};
	let host = caller
		.with_state::<AncestorQuery<(Entity, &HostedHandles)>, _>(
			|entity, hosts| hosts.get(entity).map(|(host, _)| host),
		)
		.await??;
	let host = caller.world().entity(host);
	let root = HostedHandles::root(&host, &handle).await?;
	let path = request.path()[1..].to_vec();
	request.request_parts_mut().url_mut().set_path(path);
	let router = caller
		.world()
		.with(move |world: &mut World| {
			world.run_system_cached_with::<_, Result<Entity>, _, _>(
				find_router,
				root,
			)
		})
		.await??;
	caller
		.world()
		.entity(router)
		.call::<Request, Response>(request)
		.await
}

/// The accounts [`ServeHandles`] resolves a handle through, and the root of
/// each handle's package once loaded.
#[derive(Debug, Clone, Component)]
pub struct HostedHandles {
	/// Where a handle resolves to an account and its public repo.
	directory: PdsDirectory,
	/// Each handle's package root, by handle.
	roots: HashMap<SmolStr, Entity>,
}

impl Default for HostedHandles {
	/// The network where this build speaks atproto, else nothing.
	fn default() -> Self { Self::new(PdsDirectory::network_or_offline()) }
}

impl HostedHandles {
	/// Handles resolved through `directory`.
	pub fn new(directory: PdsDirectory) -> Self {
		Self {
			directory,
			roots: default(),
		}
	}

	/// The root of `handle`'s package, loaded on its first request.
	async fn root(caller: &AsyncEntity, handle: &SmolStr) -> Result<Entity> {
		let key = handle.clone();
		let (directory, held) = caller
			.get(move |hosted: &Self| {
				(hosted.directory.clone(), hosted.roots.get(&key).copied())
			})
			.await?;
		if let Some(root) = held {
			return root.xok();
		}
		let resolved =
			Self::resolve(&directory, handle).await.map_err(|err| {
				HttpError::new(StatusCode::NOT_FOUND, err.to_string())
			})?;
		let world = caller.world();
		let root = entry_build::load_entry(
			&world,
			&resolved,
			BlobCache::local(),
			Inert,
		)
		.await?;
		// the documents its entry uses load as its tree builds, its routes
		// among them
		TemplatePending::settle(&world).await;
		let key = handle.clone();
		caller
			.get_mut(move |mut hosted: Mut<Self>| {
				hosted.roots.insert(key, root);
			})
			.await?;
		root.xok()
	}

	/// The `latest` release of the package `handle`'s home record names,
	/// read from its public repo and pinned to the cid read.
	async fn resolve(
		directory: &PdsDirectory,
		handle: &str,
	) -> Result<ResolvedEntry> {
		let did = directory.did(handle).await?;
		let public = directory.public(&did)?;
		let name = public.home_package().await?.ok_or_else(|| {
			bevyhow!("`@{handle}` has no home record, so hosts no package")
		})?;
		let variant = PackageVariant::Latest;
		let latest = public
			.get_record(&ReleaseRecord::COLLECTION, &variant.rkey(&name))
			.await?
			.ok_or_else(|| {
				bevyhow!("`@{handle}`'s home `{name}` has no release")
			})?;
		ResolvedEntry::records(PdsStore::new(public, name, variant))
			.pinned(Some(&latest.cid))
	}
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	/// The account whose home package is hosted.
	const HANDLE: &str = "beetmania.beet.org";

	/// The host's own page.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn About(_cx: ActionContext<RequestParts>) -> MediaBytes {
		MediaBytes::new_text("Host")
	}

	/// A host serving [`ServeHandles`] beside a page of its own, the
	/// account's published package reached through an offline directory.
	async fn host() -> (World, Entity, BlobStore) {
		let source = test_package::published(
			&StoreUri::parse("memory://serve-handles").unwrap(),
			"beetmania",
			&[
				(
					"main.bsx",
					r#"<Package name="beetmania" version="1.0.0"/><Router><Route path="growing" {ScenePage{document:"growing.bsx"}}/></Router>"#,
				),
				("growing.bsx", "<p>Grow beets</p>"),
			],
		)
		.await;
		let directory = PdsDirectory::default()
			.with_account(HANDLE, PackageLoader::local_pds(&source));
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = world
			.spawn((
				Router,
				ServeHandles,
				HostedHandles::new(directory),
				children![route::exchange("about", About)],
			))
			.id();
		(world, router, source)
	}

	async fn get(world: &mut World, router: Entity, path: &str) -> Response {
		world.entity_mut(router).exchange(Request::get(path)).await
	}

	/// An account's home package answers below its handle, under its own
	/// router, beside the host's own routes, and anything else is no
	/// account's.
	#[beet_core::test]
	async fn hosts_a_home_package_below_its_handle() {
		let (mut world, router, _source) = host().await;
		get(&mut world, router, "/@beetmania.beet.org/growing")
			.await
			.unwrap_str()
			.await
			.xpect_contains("Grow beets");
		get(&mut world, router, "/about")
			.await
			.unwrap_str()
			.await
			.xpect_contains("Host");
		for path in ["/growing", "/@nobody.beet.org/growing"] {
			get(&mut world, router, path)
				.await
				.status()
				.xpect_eq(StatusCode::NOT_FOUND);
		}
	}
}
