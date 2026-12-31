//! [`AccountIdentities`]: each declared account given the identity its actor
//! document holds.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Lands the [`AtprotoIdentity`] of each [`AtprotoAccount`] naming an actor,
/// read off the metadata its package lists of the document
/// ([`SceneRef::meta`]), so an entry's accounts are whole as it builds and no
/// scene is fetched for one.
pub(crate) struct AccountIdentities;

impl AccountIdentities {
	/// Observer: an account was declared.
	pub(crate) fn declared(
		ev: On<Insert<AtprotoAccount>>,
		accounts: Query<&AtprotoAccount>,
		mut commands: Commands,
	) {
		if accounts
			.get(ev.entity)
			.is_ok_and(|account| account.actor().is_some())
		{
			let entity = ev.entity;
			commands.queue(move |world: &mut World| Self::land(world, entity));
		}
	}

	/// Observer: a package was linked again, ie recompiled by a content
	/// reload, whose actors may have changed, each account at or beneath it
	/// following its own. A first link has none yet.
	///
	/// An account its actor no longer describes stops being anybody's, so
	/// nothing signs in as who it was, and is warned of: whatever asks for it
	/// next errors ([`PdsQuery`]), the rest of the runtime running on.
	pub(crate) fn relinked(
		ev: On<Insert<LinkedPackage>>,
		children: Query<&Children>,
		accounts: Query<Entity, With<AtprotoAccount>>,
		mut commands: Commands,
	) {
		for entity in children
			.iter_descendants_inclusive(ev.entity)
			.filter(|entity| accounts.contains(*entity))
		{
			commands.queue(move |world: &mut World| {
				Self::land(world, entity).map_err(|err| {
					if let Ok(mut account) = world.get_entity_mut(entity) {
						account.remove::<(AtprotoIdentity, Pds)>();
					}
					err.with_severity(Severity::Warning)
				})
			});
		}
	}

	/// Give the account on `entity` its actor's identity, unless it has it.
	///
	/// ## Errors
	/// Errors when no package is linked above it, and when the actor is no
	/// document of it or holds no identity: one the package's own compile
	/// could not see, ie an actor taken as a prop, or an edit since.
	fn land(world: &mut World, entity: Entity) -> Result {
		let Some(actor) = world
			.get_entity(entity)
			.ok()
			.and_then(|entity| entity.get::<AtprotoAccount>()?.actor().clone())
		else {
			return OK;
		};
		let identity = world
			.with_state::<LinkedPackageQuery, _>(|linked| {
				linked.get(entity)?.document_meta::<AtprotoIdentity>(&actor)
			})
			.and_then(|identity| {
				identity.ok_or_else(|| {
					bevyhow!(
						"its frontmatter holds no `[AtprotoIdentity]`, the \
						 handle and did of the account"
					)
				})
			})
			.map_err(|err| {
				bevyhow!("an account names the actor `{actor}`: {err}")
			})?;
		let mut account = world.entity_mut(entity);
		if account.get::<AtprotoIdentity>() != Some(&identity) {
			account.insert(identity);
		}
		OK
	}
}

#[cfg(all(test, feature = "compile", feature = "bsx", feature = "markdown"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	const ENTRY: &str = r#"<Package name="almanac" version="0.1.0"/>
<main>
	<AtprotoAccount actor="actors/beetmania.md" secret="BEETMANIA_BEET_ORG_OAUTH"/>
	<AtprotoAccount {AtprotoIdentity{handle:"beetlover.beet.org", did:"did:plc:xfhml5eyathkdgloyiresv4d"}}/>
</main>"#;

	/// An actor document whose account is `handle`, known by one did.
	fn actor(handle: &str) -> String {
		format!(
			"+++\n[AtprotoIdentity]\nhandle = \"{handle}\"\ndid = \
			 \"did:plc:7bxw2ljdoqcny4rio7oiqsru\"\n+++\n"
		)
	}

	/// Compile `source` and build its entry onto `root`, or only link it
	/// there again.
	async fn load(
		world: &mut World,
		source: &BlobStore,
		root: Entity,
		relink: bool,
	) -> Result {
		let source = source.clone();
		world
			.run_async_local_then(async move |world| {
				let linked = LinkedPackage::compile(
					&world,
					&source,
					&fwd_path!("main.bsx"),
					BlobCache::new(BlobStore::temp()),
				)
				.await?;
				match relink {
					true => {
						world.entity(root).insert(linked).await?;
						OK
					}
					false => linked.build_entry(&world, root).await,
				}
				.map(drop)
			})
			.await?;
		AsyncRunner::settle_async_tasks(world).await;
		world.update_local();
		OK
	}

	/// The handle of each account declared, sorted, each with its PDS.
	fn handles(world: &mut World) -> Vec<String> {
		let mut handles = world
			.query_filtered_once::<&AtprotoIdentity, (With<AtprotoAccount>, With<Pds>)>(
			)
			.into_iter()
			.map(|identity| identity.handle.to_string())
			.collect::<Vec<_>>();
		handles.sort();
		handles
	}

	/// An account is its actor's, signed in as the entry says, an account
	/// spreading its own identity beside it, and a package linked again
	/// brings the actor as it is now.
	#[beet_core::test]
	async fn an_account_is_its_actors() {
		let mut world =
			(AsyncPlugin, RecordPlugin, SceneStorePlugin, AtprotoPlugin)
				.into_world();
		let source = BlobStore::temp();
		source.insert(&fwd_path!("main.bsx"), ENTRY).await.unwrap();
		source
			.insert(
				&fwd_path!("actors/beetmania.md"),
				actor("beetmania.beet.org"),
			)
			.await
			.unwrap();
		let root = world.spawn_empty().id();
		load(&mut world, &source, root, false).await.unwrap();
		handles(&mut world)
			.xpect_eq(["beetlover.beet.org", "beetmania.beet.org"]);
		// nothing fetched the actor to know it
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let path = fwd_path!("actors/beetmania.md");
		let (_, body) = linked
			.package()
			.scene(&DocPath::from(path.clone()))
			.unwrap();
		world
			.resource::<PrefabCache>()
			.get(&linked.key(), &path, &body)
			.is_none()
			.xpect_true();

		source
			.insert(&path, actor("almanac.beet.org"))
			.await
			.unwrap();
		load(&mut world, &source, root, true).await.unwrap();
		handles(&mut world)
			.xpect_eq(["almanac.beet.org", "beetlover.beet.org"]);
	}

	/// The world of a package whose entry is `entry` and whose actor's account
	/// is `beetmania.beet.org`, built onto the entity beside it.
	async fn almanac(entry: &'static str) -> (World, BlobStore, Entity) {
		let mut world =
			(AsyncPlugin, RecordPlugin, SceneStorePlugin, AtprotoPlugin)
				.into_world();
		let source = BlobStore::temp();
		source.insert(&fwd_path!("main.bsx"), entry).await.unwrap();
		source
			.insert(
				&fwd_path!("actors/beetmania.md"),
				actor("beetmania.beet.org"),
			)
			.await
			.unwrap();
		let root = world.spawn_empty().id();
		load(&mut world, &source, root, false).await.unwrap();
		(world, source, root)
	}

	/// An account that is the entry's root follows its actor as any other
	/// does.
	#[beet_core::test]
	async fn an_account_at_the_root_follows_its_actor() {
		let (mut world, source, root) = almanac(
			r#"<AtprotoAccount actor="actors/beetmania.md"><main/></AtprotoAccount>"#,
		)
		.await;
		world.get::<AtprotoAccount>(root).xpect_some();
		handles(&mut world).xpect_eq(["beetmania.beet.org"]);
		source
			.insert(
				&fwd_path!("actors/beetmania.md"),
				actor("almanac.beet.org"),
			)
			.await
			.unwrap();
		load(&mut world, &source, root, true).await.unwrap();
		handles(&mut world).xpect_eq(["almanac.beet.org"]);
	}

	/// An account its actor stops describing is nobody's from then on, and
	/// what sits beneath it is refused rather than left with who it was.
	#[beet_core::test]
	async fn an_account_its_actor_leaves_is_nobodys() {
		let (mut world, source, root) = almanac("<main/>").await;
		let account = world
			.spawn((
				ChildOf(root),
				AtprotoAccount::default()
					.with_actor(fwd_path!("actors/beetmania.md").into()),
			))
			.id();
		world.flush();
		handles(&mut world).xpect_eq(["beetmania.beet.org"]);
		source
			.insert(&fwd_path!("actors/beetmania.md"), "# Beetmania")
			.await
			.unwrap();
		load(&mut world, &source, root, true).await.unwrap();
		handles(&mut world).xpect_empty();
		PdsQuery::resolve(&mut world, account)
			.unwrap_err()
			.to_string()
			.xpect_contains("actors/beetmania.md");
	}
}
