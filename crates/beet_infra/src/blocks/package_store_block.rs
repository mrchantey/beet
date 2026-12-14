//! The deploy-side declaration of the package store, and how a consumer finds it.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Marks the store block a package is served from: the account's public
/// repo the deploy publishes its release into ([`PackagePush`]) and every
/// compute it ships boots from ([`ServedRelease`]), ie `<S3BucketBlock
/// label="package" {PackageStoreBlock}/>`.
///
/// A marker on the store's own declaration rather than a block of its own,
/// because the store may be any [`StoreBlock`]: a bucket the deploy creates, a
/// [`StoreUriBlock`] naming one it does not. The only thing left to say is
/// WHICH, and consumers find it by this type ([`PackageStoreQuery`]) rather than
/// by a label convention. One per world, enforced by its own insert hook
/// exactly as the runtime `PackageStore` is.
///
/// Distinct from `PackageStore`, which marks the live `BlobStore` a process
/// actually booted from. That store exists before any document is read (the
/// document is read out of it), so a declaration inside the document can
/// describe the package store but never be it. Not a [`Block`] despite the name:
/// it reads as "the block that is the package store", which is what it marks.
#[derive(Debug, Default, Clone, Copy, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = hook_ext::exclusive::<PackageStoreBlock>())]
pub struct PackageStoreBlock;

impl PackageStoreBlock {
	/// The error for a marker on an entity declaring no store block, shared by
	/// the render assertion and the query so the two cannot drift.
	fn storeless(entity: Entity) -> BevyError {
		bevyhow!(
			"entity {entity} is marked `PackageStoreBlock` but declares no store \
			 block: the marker goes on the store's own declaration, ie \
			 `<S3BucketBlock label=\"package\" {{PackageStoreBlock}}/>`"
		)
	}
}

/// Render-set: a marker on an entity declaring no store block is a collected
/// error, so `validate` names it before any deploy consults the store.
pub(crate) fn assert_package_store_blocks(
	mut scopes: AncestorQuery<&mut RenderScope>,
	markers: Query<
		Entity,
		(With<PackageStoreBlock>, Without<ErasedStoreBlock>),
	>,
) {
	for entity in markers.iter() {
		if let Ok(mut scope) = scopes.get_mut(entity) {
			scope.error(PackageStoreBlock::storeless(entity));
		}
	}
}

/// The declaration a consumer resolved: the entity carrying
/// [`PackageStoreBlock`], its label, its erased store half, and the release
/// it serves once a step has read it ([`ServedRelease::ensure`]).
#[derive(Debug, Clone, Get)]
pub struct PackageStoreDecl {
	entity: Entity,
	/// The declaration's [`label`](Block::label).
	label: SmolStr,
	store: ErasedStoreBlock,
	/// The release the store serves, `None` until read or where it serves
	/// none.
	served: Option<ServedRelease>,
}

impl PackageStoreDecl {
	/// The store: the account's public repo, laid out by `EmulatorPds`.
	pub fn root(&self) -> &StoreUri { self.store.root() }

	/// The bucket the store is, for a consumer that can only address S3: the
	/// box's `aws s3 cp`. Any other kind is an error naming it, since such a
	/// consumer cannot boot from it.
	pub fn bucket_name(&self) -> Result<SmolStr> {
		match self.root() {
			StoreUri::S3 { name, .. } => name.clone().xok(),
			other => bevybail!(
				"the package store `{}` is `{other}`, but this compute reads its \
				 binary from an s3:// bucket: declare it as one, ie \
				 `<S3BucketBlock label=\"package\" {{PackageStoreBlock}}/>`",
				self.label
			),
		}
	}

	/// The release the store serves, refused where none was read: a step
	/// rendering a compute reads it first ([`ServedRelease::ensure`]).
	///
	/// ## Errors
	/// Errors when the store serves no release.
	pub fn served_or_err(&self) -> Result<&ServedRelease> {
		self.served.as_ref().ok_or_else(|| {
			bevyhow!(
				"the package store `{}` serves no release: publish one with a \
				 `<PackagePush package=\"..\"/>` in the stack's deploy",
				self.root()
			)
		})
	}

	/// What a process booting the release the store serves is launched with
	/// ([`ServedRelease::bootstrap`]), nothing at all where it serves none, ie
	/// a `validate` before the first deploy.
	pub fn bootstrap(&self) -> BootstrapConfig {
		self.served
			.as_ref()
			.map(ServedRelease::bootstrap)
			.unwrap_or_default()
	}

	/// The store as `caller`'s deploy reaches it. Its own uri where a deploy
	/// can dial it, ie an `s3://` bucket. An R2 bucket (an [`R2BucketBlock`],
	/// or a declaration carrying a [`CloudflareAccess`] over a bucket) is one
	/// its computes read through a binding or a pair of their own, so the
	/// deploy reaches it over R2's S3 api as the deploy token's pair, at the
	/// stack's account, or under a [`WranglerDev`] as the local bucket's
	/// directory.
	///
	/// ## Errors
	/// Errors when the store has no backend in this build, and for an R2
	/// bucket when no declaration grants the deploy its write, the stack
	/// declares no account or the token derives no pair.
	pub async fn reach(
		&self,
		caller: &AsyncEntity,
	) -> Result<PackageStoreReach> {
		let entity = self.entity;
		let r2 = caller
			.with_world(move |world, caller| -> Result<_> {
				let (stack, local) =
					world
						.with_state::<(StackQuery, AncestorQuery<&WranglerDev>), _>(
							|(stacks, wrangler_dev)| {
								(
									stacks.resolve(entity),
									wrangler_dev.get(caller).is_ok(),
								)
							},
						);
				let Some((access, bucket)) =
					Self::r2_bucket(world, entity, &stack)?
				else {
					return Ok(None);
				};
				if local {
					return R2Reach::Local(bucket).xsome().xok();
				}
				let account = stack.cloudflare_account()?.clone();
				R2Reach::Remote(access, account, bucket).xsome().xok()
			})
			.await??;
		let store = match r2 {
			None => BlobStore::from_uri(self.root())?,
			Some(R2Reach::Local(bucket)) => {
				BlobStore::new(FsStore::new(WranglerDev::bucket_dir(&bucket)?))
			}
			#[cfg(all(feature = "deploy", not(target_arch = "wasm32")))]
			Some(R2Reach::Remote(access, account, bucket)) => {
				let (access_key, secret_key) =
					access.r2_credentials(account.id()).await?;
				BlobStore::new(
					S3Store::r2(account.id(), bucket).with_credentials(
						AwsCredentials::new(access_key, secret_key),
					),
				)
			}
			#[cfg(not(all(feature = "deploy", not(target_arch = "wasm32"))))]
			Some(R2Reach::Remote(_, _, bucket)) => bevybail!(
				"the package store `{bucket}` is an R2 bucket, which only a \
				 deploy build reaches"
			),
		};
		PackageStoreReach::new(self.root().clone(), store).xok()
	}
}

impl PackageStoreDecl {
	/// The R2 bucket the declaration `entity` is at `stack`, with the access
	/// granting the deploy its write: an [`R2BucketBlock`] bound by a Worker,
	/// whose declaration names the write, or a block naming its bucket on its
	/// own [`CloudflareAccess`]. `None` for any other store.
	fn r2_bucket(
		world: &World,
		entity: Entity,
		stack: &ResolvedStack,
	) -> Result<Option<(CloudflareAccess, SmolStr)>> {
		// the block rides the cloudflare provider config, as its module does
		#[cfg(feature = "cloudflare_dns")]
		if let Some(block) = world.get::<R2BucketBlock>(entity) {
			let bucket = SmolStr::from(block.bucket_name(stack));
			let access = world
				.get::<R2BucketConsumers>(entity)
				.into_iter()
				.flat_map(|consumers| consumers.iter())
				.find_map(|consumer| world.get::<CloudflareAccess>(consumer))
				.cloned()
				.ok_or_else(|| {
					bevyhow!(
						"the package store `{bucket}` is an R2 bucket no Worker \
						 binds, and the Worker's declaration is what grants the \
						 deploy its write: bind it, ie `<CloudflareWorkerBlock \
						 {{R2BucketRef($entity:package)}}/>`"
					)
				})?;
			return Some((access, bucket)).xok();
		}
		let Some(access) = world.get::<CloudflareAccess>(entity) else {
			return Ok(None);
		};
		access
			.bucket(world, entity, stack)
			.map(|bucket| (access.clone(), bucket))
			.xok()
	}
}

/// How a deploy reaches an R2 package store.
enum R2Reach {
	/// The local bucket of a `wrangler dev`, by its name.
	Local(SmolStr),
	/// R2's S3 api, as the deploy token's pair at the account.
	Remote(CloudflareAccess, CloudflareAccount, SmolStr),
}

/// A package store as a deploy reaches it: the uri its computes boot from,
/// and the store the deploy reads and writes through. The two name one
/// bucket, but a Worker reads its bucket through a binding no deploy can
/// dial, so a deploy may reach it another way
/// ([`PackageStoreDecl::reach`]). Two are equal when they name the same uri.
#[derive(Debug, Clone)]
pub struct PackageStoreReach {
	/// The store as its computes boot from it.
	uri: StoreUri,
	/// The store as the deploy reads and writes it.
	store: BlobStore,
}

impl PartialEq for PackageStoreReach {
	fn eq(&self, other: &Self) -> bool { self.uri == other.uri }
}

impl PackageStoreReach {
	/// A store computes boot from as `uri` and a deploy reaches as `store`.
	pub fn new(uri: StoreUri, store: BlobStore) -> Self { Self { uri, store } }

	/// A store a deploy reaches as its computes do, by `uri`.
	///
	/// ## Errors
	/// Errors when this build has no backend for the store.
	pub fn of_uri(uri: StoreUri) -> Result<Self> {
		let store = BlobStore::from_uri(&uri)?;
		Self::new(uri, store).xok()
	}

	/// The store as its computes boot from it.
	pub fn uri(&self) -> &StoreUri { &self.uri }

	/// The store as the deploy reads and writes it.
	pub fn store(&self) -> &BlobStore { &self.store }

	/// The account's public repo laid out in the store by [`EmulatorPds`],
	/// answering for [`ServedRelease::did`].
	pub fn repo(&self) -> Pds {
		Pds::new(EmulatorPds::new(ServedRelease::did(), self.store.clone()))
	}
}

impl core::fmt::Display for PackageStoreReach {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		self.uri.fmt(f)
	}
}

#[cfg(test)]
impl PackageStoreBlock {
	/// The bucket [`test_store`](Self::test_store) names.
	pub(crate) const TEST_BUCKET: &'static str = "test-package";

	/// An S3 package store for a render test, declared as a bare uri so it
	/// emits no resource and no grant of its own.
	pub(crate) fn test_store() -> impl Bundle {
		(
			StoreUriBlock::new(
				"package",
				StoreUri::parse(&format!("s3://{}", Self::TEST_BUCKET))
					.unwrap(),
			),
			PackageStoreBlock,
		)
	}
}

/// Resolves the [`PackageStoreBlock`] a consumer reads.
///
/// A template needing the store at build (a compute baking the uri it boots
/// from) resolves it in an `On<Ready>` observer rather than at spawn: a sibling
/// declaration, possibly a forward one, lands its erased half through the
/// command queue, and by [`Ready`] every declaration in the document has.
#[derive(SystemParam)]
pub struct PackageStoreQuery<'w, 's> {
	stacks: StackQuery<'w, 's>,
	package_stores: Query<
		'w,
		's,
		(
			Entity,
			Option<&'static ErasedBlock>,
			Option<&'static ErasedStoreBlock>,
			Option<&'static ServedRelease>,
		),
		With<PackageStoreBlock>,
	>,
}

impl PackageStoreQuery<'_, '_> {
	/// The package store declared under `entity`'s stack, `None` when it declares
	/// none: a stack that serves no document (a bucket-only example) has no
	/// package store, and one under ANOTHER stack is that stack's. A consumer
	/// outside every stack sees the process's one.
	pub fn find(&self, entity: Entity) -> Result<Option<PackageStoreDecl>> {
		let declared = self.stacks.declared(entity).ok();
		let Some((marker, erased, store, served)) =
			self.package_stores.iter().find(|(marker, ..)| {
				declared
					.as_ref()
					.is_none_or(|declared| declared.contains(marker))
			})
		else {
			return Ok(None);
		};
		let (Some(erased), Some(store)) = (erased, store) else {
			return Err(PackageStoreBlock::storeless(marker));
		};
		Some(PackageStoreDecl {
			entity: marker,
			label: erased.label.clone(),
			// the stack as this query sees it rather than as the declaration
			// landed, so a render at another stage names that stage's store
			store: store.reproject(&self.stacks.resolve(marker))?,
			served: served.cloned(),
		})
		.xok()
	}

	/// [`find`](Self::find) for a consumer that cannot do without it, ie a
	/// compute baking the uri it boots from: an undeclared package store is an
	/// error naming what to declare and where.
	pub fn get(&self, entity: Entity) -> Result<PackageStoreDecl> {
		self.find(entity)?.ok_or_else(|| {
			match self.package_stores.iter().next() {
				Some((other, ..)) => bevyhow!(
					"the package store is declared on entity {other}, under a \
					 different stack than this consumer's: a compute only reads \
					 the stores declared under its own `<Stack>`, so declare it \
					 there"
				),
				None => bevyhow!(
					"no package store declared: mark the store block the package \
					 is served from, ie `<S3BucketBlock label=\"package\" \
					 {{PackageStoreBlock}}/>`"
				),
			}
		})
	}

	/// The [`BootstrapConfig`] a process this launch deploys boots with: the
	/// release the stack's package store serves
	/// ([`PackageStoreDecl::bootstrap`]), a deploy target adding only what its
	/// transport needs. Read as the render runs, so whichever release the
	/// launch pushed or rolled back to is the one baked.
	pub fn bootstrap(&self, entity: Entity) -> Result<BootstrapConfig> {
		self.get(entity)?.bootstrap().xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	fn world() -> World {
		let mut world = InfraPlugin.into_world();
		world.init_resource::<RuntimeConfig>();
		world
	}

	fn package_block() -> StoreUriBlock {
		StoreUriBlock::new("package", StoreUri::parse("s3://bucket").unwrap())
	}

	/// A stack declaring `blocks`, returning the entity of a consumer declared
	/// beside them.
	fn stack_with(world: &mut World, blocks: impl Bundle) -> Entity {
		let stack = world
			.spawn((Stack::new(stack_name!("app")), children![
				blocks,
				Name::new("consumer")
			]))
			.id();
		world.flush();
		world
			.entity(stack)
			.get::<Children>()
			.unwrap()
			.iter()
			.find(|child| world.get::<Name>(*child).is_some())
			.unwrap()
	}

	/// A consumer under the stack finds the marked store by type.
	#[beet_core::test]
	fn resolves_the_marked_store() {
		let mut world = world();
		let consumer =
			stack_with(&mut world, (package_block(), PackageStoreBlock));
		let package_store = world
			.with_state::<PackageStoreQuery, _>(|package_stores| {
				package_stores.get(consumer)
			})
			.unwrap();
		package_store.label().as_str().xpect_eq("package");
		package_store.root().to_string().xpect_eq("s3://bucket");
		package_store
			.bucket_name()
			.unwrap()
			.as_str()
			.xpect_eq("bucket");
		// nothing read yet, so nothing to boot
		package_store.served().xpect_none();
		package_store
			.bootstrap()
			.xpect_eq(BootstrapConfig::default());
	}

	/// A stack declaring no package store finds none, and a consumer that cannot
	/// do without one is told what to declare.
	#[beet_core::test]
	fn an_undeclared_store_is_none_or_a_named_error() {
		let mut world = world();
		let consumer = stack_with(&mut world, package_block());
		world.with_state::<PackageStoreQuery, _>(|package_stores| {
			package_stores.find(consumer).unwrap().xpect_none();
			package_stores
				.get(consumer)
				.unwrap_err()
				.to_string()
				.xpect_contains("no package store declared");
		});
	}

	/// Another stack's package store is that stack's: a consumer elsewhere finds
	/// none, and the error names where the store actually is.
	#[beet_core::test]
	fn another_stacks_store_is_not_this_ones() {
		let mut world = world();
		stack_with(&mut world, (package_block(), PackageStoreBlock));
		let consumer = stack_with(&mut world, ());
		world.with_state::<PackageStoreQuery, _>(|package_stores| {
			package_stores.find(consumer).unwrap().xpect_none();
			package_stores
				.get(consumer)
				.unwrap_err()
				.to_string()
				.xpect_contains("under a different stack");
		});
	}

	/// The marker belongs on a store block: alone it is an error at the query
	/// and at the render, so `validate` reports it before any deploy.
	#[beet_core::test]
	fn a_storeless_marker_errors() {
		let mut world = world();
		let consumer = stack_with(&mut world, PackageStoreBlock);
		world.with_state::<PackageStoreQuery, _>(|package_stores| {
			package_stores
				.find(consumer)
				.unwrap_err()
				.to_string()
				.xpect_contains("declares no store block");
		});
		RenderScope::test_render(|parent| {
			parent.spawn(PackageStoreBlock);
		})
		.0
		.finish()
		.unwrap_err()
		.to_string()
		.xpect_contains("declares no store block");
	}

	/// One package store per world, whatever the stacks.
	#[beet_core::test]
	#[should_panic = "exactly one `PackageStoreBlock`"]
	fn rejects_a_second_marker() {
		let mut world = world();
		world.spawn((package_block(), PackageStoreBlock));
		world.spawn((package_block(), PackageStoreBlock));
		world.flush();
	}
}
