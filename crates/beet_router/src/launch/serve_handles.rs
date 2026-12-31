//! [`ServeHandles`]: each account's home package, hosted at `/@<handle>`.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use core::time::Duration;

/// Hosts the package each account names its home at `/@<handle>`: the
/// handle resolved to a did and its public repo ([`PdsDirectory`]), the
/// repo's [`HomeRecord`] read for the package, and that package's `latest`
/// release loaded anonymously from its records, pinned to the cid read,
/// onto a root of its own. Its router, its store and its cascade are its
/// own, so nothing the host declares reaches it, and a request below the
/// handle is answered by its router with the handle stripped,
/// `/@beetmania.beet.org/docs` its `/docs`, the urls its pages render rooted
/// under the handle ([`UrlMount`]).
///
/// Its path is `@:handle/*path?` wherever it is mounted, `@beetmania.beet.org`
/// being how the network writes a handle, which the urls of the pages it
/// hosts are rooted under. A static route of the host's at the same level
/// answers first (the [`RouteTree`]'s precedence) and any param is the
/// hosted package's to read. Each handle's package loads once however many
/// first requests arrive together, and serves for
/// [`refresh`](HostedHandles::with_refresh) before its `latest` is read
/// again, a newer release loaded in its place and the old root despawned once
/// no request holds it. A handle naming no account, or an account with no
/// home or no release of it, answers `404`.
///
/// A hosted page is of the host's own origin, so its package's script files and
/// runtime run with all that origin's access, the host's storage and sessions
/// among it: a host keeping any there serves handles from an origin of their own.
///
/// ```bsx
/// <Router><ServeHandles/>..</Router>
/// ```
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(HostedHandles, PathPartial = PathPartial::new("@:handle"))]
pub async fn ServeHandles(
	/// The path in the hosted package, its home when absent.
	#[param(path)]
	path: Option<Vec<SmolStr>>,
	_any: AnyParams,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let route = cx.caller.clone();
	let mut request = cx.take();
	let handle = request.captures().joined("handle").unwrap_or_default();
	let path = path.unwrap_or_default();
	let (root, _held) = HostedHandles::root(&route, &handle).await?;
	let parts = request.request_parts_mut();
	parts.push_mount(&format!("@{handle}"));
	parts.url_mut().set_path(path);
	let mount = UrlMount::of(parts);
	let world = route.world();
	let router = world
		.with(move |world: &mut World| {
			world.run_system_cached_with::<_, Result<Entity>, _, _>(
				find_router,
				root,
			)
		})
		.await??;
	world
		.entity(router)
		.call::<Request, Response>(request)
		.await
		.map(|response| match mount {
			Some(mount) => mount.rebase_response(response),
			None => response,
		})
}

/// The accounts [`ServeHandles`] resolves a handle through, and each handle's
/// package once loaded.
#[derive(Debug, Component, SetWith)]
pub struct HostedHandles {
	/// Where a handle resolves to an account and its public repo.
	#[set_with(skip)]
	directory: PdsDirectory,
	/// How long a loaded release serves before its handle's `latest` is read
	/// again, a minute by default.
	refresh: Duration,
	/// Each handle's package, behind a lock of its own so the requests that
	/// arrive before it loads wait for one load.
	#[set_with(skip)]
	hosted: HashMap<SmolStr, Arc<async_lock::Mutex<Option<HostedPackage>>>>,
	/// Packages a newer release replaced, despawned once no request holds
	/// them.
	#[set_with(skip)]
	retired: Vec<HostedPackage>,
}

/// One handle's loaded release.
#[derive(Debug)]
struct HostedPackage {
	/// The root its entry loaded onto.
	root: Entity,
	/// The cid of the `latest` release record it was loaded from.
	cid: Cid,
	/// When `latest` was last read.
	checked: Instant,
	/// The requests forwarded into it and not yet answered.
	in_flight: RouteInFlight,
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
			refresh: Duration::from_secs(60),
			hosted: default(),
			retired: default(),
		}
	}

	/// The root of `handle`'s package on the [`HostedHandles`] of `route`,
	/// loaded on its first request and again when its `latest` has moved,
	/// held in flight until the guard drops.
	async fn root(
		route: &AsyncEntity,
		handle: &str,
	) -> Result<(Entity, InFlightGuard)> {
		let key = SmolStr::from(handle);
		let (directory, refresh, slot) = route
			.get_mut(move |mut hosted: Mut<Self>| {
				let slot = hosted.hosted.entry(key).or_default().clone();
				(hosted.directory.clone(), hosted.refresh, slot)
			})
			.await?;
		Self::despawn_idle(route).await?;
		let mut held = slot.lock().await;
		if let Some(package) = held.as_mut()
			&& package.checked.elapsed() < refresh
		{
			return (package.root, package.in_flight.begin()).xok();
		}
		let (name, public, latest) =
			Self::latest(&directory, handle).await.map_err(|err| {
				HttpError::new(StatusCode::NOT_FOUND, err.to_string())
			})?;
		if let Some(package) = held.as_mut()
			&& package.cid == latest.cid
		{
			package.checked = Instant::now();
			return (package.root, package.in_flight.begin()).xok();
		}
		let resolved = ResolvedEntry::records(PdsStore::new(
			public,
			name,
			PackageVariant::Latest,
		))
		.pinned(Some(&latest.cid))?;
		let world = route.world();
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
		let package = HostedPackage {
			root,
			cid: latest.cid,
			checked: Instant::now(),
			in_flight: default(),
		};
		let guard = package.in_flight.begin();
		if let Some(replaced) = held.replace(package) {
			route
				.get_mut(move |mut hosted: Mut<Self>| {
					hosted.retired.push(replaced)
				})
				.await?;
		}
		(root, guard).xok()
	}

	/// Despawn every retired package no request holds any more.
	async fn despawn_idle(route: &AsyncEntity) -> Result {
		let idle = route
			.get_mut(|mut hosted: Mut<Self>| {
				let (idle, held) = core::mem::take(&mut hosted.retired)
					.into_iter()
					.partition::<Vec<_>, _>(|package| {
						package.in_flight.is_idle()
					});
				hosted.retired = held;
				idle
			})
			.await?;
		if idle.is_empty() {
			return Ok(());
		}
		route
			.world()
			.with(move |world: &mut World| {
				for package in idle {
					if let Ok(entity) = world.get_entity_mut(package.root) {
						entity.despawn();
					}
				}
			})
			.await;
		Ok(())
	}

	/// The package `handle`'s home record names, the public repo holding it
	/// and its `latest` release record.
	async fn latest(
		directory: &PdsDirectory,
		handle: &str,
	) -> Result<(PackageName, Pds, RecordEntry)> {
		let did = directory.did(handle).await?;
		let public = directory.public(&did)?;
		let name = public.home_package().await?.ok_or_else(|| {
			bevyhow!("`@{handle}` has no home record, so hosts no package")
		})?;
		let latest = public
			.get_record(
				&ReleaseRecord::COLLECTION,
				&PackageVariant::Latest.rkey(&name),
			)
			.await?
			.ok_or_else(|| {
				bevyhow!("`@{handle}`'s home `{name}` has no release")
			})?;
		(name, public, latest).xok()
	}
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;
	use core::time::Duration;

	/// The account whose home package is hosted.
	const HANDLE: &str = "beetmania.beet.org";

	/// The host's own page.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn About(_cx: ActionContext<RequestParts>) -> MediaBytes {
		MediaBytes::new_text("Host")
	}

	/// The hosted package at `version`, its growing page saying `growing`.
	fn package(version: &str, growing: &str) -> Vec<(&'static str, String)> {
		vec![
			(
				"main.bsx",
				format!(
					r#"<Package name="beetmania" version="{version}"/><Router><Route path="growing" {{ScenePage{{document:"growing.bsx"}}}}/><Redirect path="grow" redirect="/growing"/></Router>"#
				),
			),
			(
				"growing.bsx",
				format!(r#"<p>{growing}</p><a href="/docs">Docs</a>"#),
			),
		]
	}

	/// `files` as the borrowed pairs the publisher takes.
	fn borrowed<'a>(
		files: &'a [(&'static str, String)],
	) -> Vec<(&'a str, &'a str)> {
		files
			.iter()
			.map(|(path, text)| (*path, text.as_str()))
			.collect()
	}

	/// A host serving [`ServeHandles`] from a `source` store of its own,
	/// refreshing every `refresh`, beside a
	/// page of its own and an `@about` page its statics answer first, the
	/// account's published package reached through an offline directory.
	async fn host(
		source: &str,
		refresh: Duration,
	) -> (World, Entity, BlobStore) {
		let files = package("1.0.0", "Grow beets");
		let source = test_package::published(
			&StoreUri::parse(&format!("memory://{source}")).unwrap(),
			"beetmania",
			&borrowed(&files),
		)
		.await;
		let directory = PdsDirectory::default()
			.with_account(HANDLE, PackageLoader::local_pds(&source));
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = world
			.spawn((Router, children![
				route::exchange("about", About),
				route::exchange("@about", About),
				(
					ServeHandles,
					HostedHandles::new(directory).with_refresh(refresh)
				),
			]))
			.id();
		(world, router, source)
	}

	async fn get(world: &mut World, router: Entity, path: &str) -> Response {
		world.entity_mut(router).exchange(Request::get(path)).await
	}

	/// The routers in `world`, the host's and one per package loaded.
	fn routers(world: &mut World) -> usize {
		world
			.query_filtered::<(), With<Router>>()
			.iter(world)
			.count()
	}

	/// An account's home package answers below its handle, under its own
	/// router, beside the host's own routes, its links rooted under the
	/// handle, and anything else is no account's.
	#[beet_core::test]
	async fn hosts_a_home_package_below_its_handle() {
		let (mut world, router, _source) =
			host("serve-handles-hosts", Duration::from_secs(60)).await;
		get(&mut world, router, "/@beetmania.beet.org/growing")
			.await
			.unwrap_str()
			.await
			.xpect_contains("Grow beets")
			.xpect_contains(r#"href="/@beetmania.beet.org/docs""#);
		for path in ["/about", "/@about"] {
			get(&mut world, router, path)
				.await
				.unwrap_str()
				.await
				.xpect_contains("Host");
		}
		for path in ["/growing", "/@nobody.beet.org/growing"] {
			get(&mut world, router, path)
				.await
				.status()
				.xpect_eq(StatusCode::NOT_FOUND);
		}
	}

	/// A hosted package's redirect stays below its handle.
	#[beet_core::test]
	async fn a_redirect_stays_below_the_handle() {
		let (mut world, router, _source) =
			host("serve-handles-redirect", Duration::from_secs(60)).await;
		get(&mut world, router, "/@beetmania.beet.org/grow")
			.await
			.response_parts()
			.headers()
			.get::<header::Location>()
			.unwrap()
			.unwrap()
			.xpect_eq("/@beetmania.beet.org/growing");
	}

	/// Two first requests arriving together load the package once.
	#[beet_core::test]
	async fn first_requests_together_load_once() {
		let (mut world, router, _source) =
			host("serve-handles-together", Duration::from_secs(60)).await;
		world
			.entity_mut(router)
			.run_async_then(async move |router| {
				for response in async_ext::join_all([
					router
						.exchange(Request::get("/@beetmania.beet.org/growing")),
					router
						.exchange(Request::get("/@beetmania.beet.org/growing")),
				])
				.await
				{
					response.unwrap_str().await.xpect_contains("Grow beets");
				}
			})
			.await;
		routers(&mut world).xpect_eq(2);
	}

	/// A newer release is served once the refresh passes, and the root it
	/// replaced is despawned.
	#[beet_core::test]
	async fn a_newer_release_replaces_the_old() {
		let (mut world, router, source) =
			host("serve-handles-newer", Duration::ZERO).await;
		let path = "/@beetmania.beet.org/growing";
		get(&mut world, router, path)
			.await
			.unwrap_str()
			.await
			.xpect_contains("Grow beets");
		let files = package("1.0.1", "Grow more beets");
		test_package::publish(&source, "beetmania", &borrowed(&files)).await;
		for _ in 0..2 {
			get(&mut world, router, path)
				.await
				.unwrap_str()
				.await
				.xpect_contains("Grow more beets");
		}
		routers(&mut world).xpect_eq(2);
	}
}
