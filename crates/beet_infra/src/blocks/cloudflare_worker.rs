//! Cloudflare Workers deploy block.
//!
//! Like [`CloudflareContainerBlock`](crate::prelude::CloudflareContainerBlock)
//! this is wrangler-provisioned rather than terraform, but it deploys `beet-cli`
//! compiled to wasm as the Worker itself rather than a container. The Worker
//! reads its release from R2 through the native `worker::Bucket` binding (the
//! only wasm-compatible R2 access), so it needs no S3 credentials at runtime:
//! the bucket, an [`R2BucketBlock`] the stack's apply creates, is bound to the
//! Worker by relation ([`R2BucketRef`]).
use crate::prelude::*;
use beet_core::prelude::*;

/// Configuration for deploying `beet-cli` (wasm) to a Cloudflare Worker,
/// binding the [`R2BucketBlock`] it serves its release from by relation:
/// `<R2BucketBlock bx:ref="package" label="package" {PackageStoreBlock}/>`
/// beside `<CloudflareWorkerBlock label="site" {R2BucketRef($entity:package)}/>`.
///
/// The bucket is the stack's package store, which a native compute reads over
/// the S3 api: a deploy publishes the release into it ([`PackagePush`],
/// reaching it as the deploy token's pair, so this block declares object
/// write on the bucket it binds), then bakes the release, read through the
/// binding (`r2://<binding>`) and pinned to its cid, into the Worker's
/// `vars`, so the Worker boots it from `BEET_PACKAGE` exactly as a native
/// binary boots from `--package`.
///
/// The Worker's name composes through the ancestor [`Stack`] as a bucket's
/// does ([`worker_name`](Self::worker_name)), so each stage deploys its own
/// Worker over its own bucket and two stages share nothing.
#[derive(Debug, Clone, Get, SetWith, Component, Reflect)]
#[reflect(Component, Default)]
#[require(
	CloudflareAccess = CloudflareAccess::new::<Self>(&[
		TokenPermission::BUCKET_ITEM_WRITE,
	])
	.with_bucket(|world, entity, stack| {
		Self::bound_bucket(world, entity)
			.map(|bucket| bucket.bucket_name(stack).into())
	})
)]
#[component(immutable)]
pub struct CloudflareWorkerBlock {
	/// The Worker's label, composed with the stack into its name
	/// ([`worker_name`](Self::worker_name)).
	label: SmolStr,
	/// The wrangler R2 binding name the Worker resolves its bucket from, ie the
	/// `SITE_BUCKET` in `env.SITE_BUCKET`. Written into the generated
	/// `wrangler.jsonc` and, as the `pds=r2://<binding>` of its release, into
	/// the Worker's `BEET_PACKAGE` var, so the two cannot drift.
	binding: SmolStr,
	/// Plain `vars` injected into the Worker (non-secret), eg a deploy id.
	env_vars: Vec<Variable>,
	/// Hostnames this Worker answers on, each deployed as a wrangler *custom
	/// domain*: wrangler creates the zone record and the edge certificate for
	/// it, so the name is served over https with nothing else to declare. Empty
	/// leaves the Worker reachable only at its `workers.dev` host.
	///
	/// The record is therefore wrangler's, not terraform's, so a stack never
	/// declares a [`DnsRecord`] for the same name: the render refuses one,
	/// since wrangler would override it silently, leaving tofu's state naming
	/// a record the zone no longer holds.
	#[set_with(skip)]
	routes: Vec<SmolStr>,
	/// The most the upload may weigh uncompressed, in MiB, the one size
	/// Cloudflare limits: a deploy over it is refused before the upload,
	/// naming both. Cloudflare's own limit,
	/// [`SIZE_LIMIT_MIB`](Self::SIZE_LIMIT_MIB), by default; a stack declares
	/// less to hear of growth before the limit refuses it.
	size_budget_mib: u32,
	/// The `beet-cli` features the Worker builds with beside `cloudflare`, ie
	/// `sqlite`, which a Worker whose objects run partition actions or write
	/// a SQLite archive needs.
	features: Vec<SmolStr>,
}

impl Default for CloudflareWorkerBlock {
	fn default() -> Self { Self::new("worker") }
}

impl CloudflareWorkerBlock {
	/// The uncompressed size Cloudflare limits a Worker's upload to, in MiB,
	/// on every plan (`.agents/reports/workers-size.md` section 1).
	pub const SIZE_LIMIT_MIB: u32 = 64;

	/// Create a block for the given worker label.
	pub fn new(label: impl Into<SmolStr>) -> Self {
		Self {
			label: label.into(),
			binding: "SITE_BUCKET".into(),
			env_vars: Vec::new(),
			routes: Vec::new(),
			size_budget_mib: Self::SIZE_LIMIT_MIB,
			features: Vec::new(),
		}
	}

	/// Serve this Worker at `host` as a custom domain, ie
	/// `mta-sts.stalwart.beetmash.com`. See [`routes`](Self::routes).
	pub fn with_route(mut self, host: impl Into<SmolStr>) -> Self {
		self.routes.push(host.into());
		self
	}

	/// The Worker's name at the account, composed through the stack as every
	/// resource is, ie `beetmania--prod--site`; its `workers.dev` host is
	/// `<name>.<account-subdomain>.workers.dev`.
	pub fn worker_name(&self, stack: &ResolvedStack) -> String {
		stack.resource_name(self.label.clone())
	}

	/// The [`R2BucketBlock`] the Worker on `entity` binds ([`R2BucketRef`]),
	/// `None` where it binds none.
	pub fn bound_bucket(
		world: &World,
		entity: Entity,
	) -> Option<&R2BucketBlock> {
		world
			.get::<R2BucketRef>(entity)
			.and_then(|bucket| world.get::<R2BucketBlock>(bucket.0))
	}

	/// The release's uri as the Worker reads it, its store `r2://<binding>`.
	pub fn binding_uri(&self) -> StoreUri {
		StoreUri::R2 {
			name: self.binding.clone(),
			path_prefix: None,
		}
	}
}

impl Block for CloudflareWorkerBlock {
	fn label(&self) -> &SmolStr { &self.label }
}

/// Render-set: a hostname is owned by one declaration. A Worker's custom
/// domain is a record wrangler creates, overriding one in its way silently
/// without a terminal, so a stack declaring a [`DnsRecord`] for the same
/// authority would leave tofu's state naming a record the zone no longer
/// holds: refused, naming both.
pub(crate) fn assert_one_owner_per_host(
	mut scopes: AncestorQuery<&mut RenderScope>,
	stacks: StackQuery,
	workers: Query<(Entity, &CloudflareWorkerBlock)>,
	records: Query<(Entity, &DnsRecord)>,
) {
	for (worker, block) in workers.iter() {
		let Ok((root, stack)) = stacks.root(worker) else {
			continue;
		};
		let claimed = records
			.iter()
			.filter(|(record, _)| {
				stacks.root(*record).is_ok_and(|(other, _)| other == root)
			})
			.filter(|(_, record)| {
				record
					.stage
					.as_ref()
					.is_none_or(|stage| stage == stack.stage())
			})
			.filter(|(_, record)| block.routes().contains(&record.authority))
			.map(|(_, record)| record.authority.clone())
			.collect::<Vec<_>>();
		let Ok(mut scope) = scopes.get_mut(worker) else {
			continue;
		};
		for authority in claimed {
			scope.error(bevyhow!(
				"`{authority}` is declared twice: as a `<DnsRecord \
				 authority=\"{authority}\"/>` and as a custom domain of the \
				 Worker `{}`, whose deploy overrides the record, leaving the \
				 apply's state naming one the zone no longer holds. Declare it \
				 once, the record removed where the Worker serves it",
				block.label()
			));
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A Worker under `stage` binding a bucket, and its world.
	fn worker_at(stage: StageName) -> (World, Entity) {
		let mut world = InfraPlugin.into_world();
		world.init_resource::<RuntimeConfig>();
		let stack = world
			.spawn((
				Stack::new(stack_name!("beetmania")).with_stage(stage),
				CloudflareAccount::new("acct123"),
			))
			.id();
		let bucket = world
			.spawn((
				ChildOf(stack),
				R2BucketBlock::new("package").with_accept_data_loss(true),
				PackageStoreBlock,
			))
			.id();
		let worker = world
			.spawn((
				ChildOf(stack),
				CloudflareWorkerBlock::new("site"),
				R2BucketRef(bucket),
			))
			.id();
		world.flush();
		(world, worker)
	}

	/// The Worker and the bucket it binds compose through the stack, so dev
	/// and prod name nothing in common, and the block declares object write
	/// over the bucket it binds, at each stage that stage's.
	#[beet_core::test]
	fn each_stage_names_its_own_worker_and_bucket() {
		let names = |stage: StageName| {
			let (mut world, worker) = worker_at(stage);
			let stack = world
				.with_state::<StackQuery, _>(|stacks| stacks.resolve(worker));
			let block = world.get::<CloudflareWorkerBlock>(worker).unwrap();
			let access = CloudflareAccess::of(world.entity(worker)).unwrap();
			access
				.permissions()
				.xpect_eq(&[TokenPermission::BUCKET_ITEM_WRITE][..]);
			(
				block.worker_name(&stack),
				access.bucket(&world, worker, &stack).unwrap(),
			)
		};
		let dev = names(StageName::DEV);
		let prod = names(StageName::PROD);
		dev.0.as_str().xpect_eq("beetmania--dev--site");
		dev.1.as_str().xpect_eq("beetmania--dev--package");
		prod.0.as_str().xpect_eq("beetmania--prod--site");
		prod.1.as_str().xpect_eq("beetmania--prod--package");
	}

	/// A hostname declared both as a record and as a Worker's custom domain
	/// is refused at render, naming both; one staged away from the stack's
	/// stage is not published by it, so it claims nothing.
	#[beet_core::test]
	fn refuses_a_host_declared_twice() {
		let render = |stage: Option<StageName>| {
			let (scope, _dir) =
				RenderScope::test_render_zoned("example.org", move |parent| {
					let bucket = parent
						.spawn((
							R2BucketBlock::new("package")
								.with_accept_data_loss(true),
							CloudflareAccount::new("acct123"),
						))
						.id();
					parent.spawn((
						CloudflareWorkerBlock::new("site")
							.with_route("example.org"),
						R2BucketRef(bucket),
					));
					parent.spawn(DnsRecord {
						authority: "example.org".into(),
						proxied: true,
						stage,
					});
				});
			scope.finish().map(|_| ())
		};
		render(None)
			.unwrap_err()
			.to_string()
			.xpect_contains("`example.org` is declared twice")
			.xpect_contains("<DnsRecord authority=\"example.org\"/>")
			.xpect_contains("Worker `site`");
		render(Some(StageName::parse("elsewhere").unwrap())).unwrap();
	}
}
