//! Cloudflare Workers deploy block.
//!
//! Like [`CloudflareContainerBlock`](crate::prelude::CloudflareContainerBlock)
//! this is wrangler-provisioned rather than terraform, but it deploys `beet-cli`
//! compiled to wasm as the Worker itself rather than a container. The Worker
//! reads its release from R2 through the native `worker::Bucket` binding (the
//! only wasm-compatible R2 access), so it needs no S3 credentials at runtime:
//! the bucket, an [`R2BucketBlock`] the stack's apply creates, is bound to the
//! Worker by relation ([`R2BucketRef`]), under the [`R2Binding`] it names.
use crate::prelude::*;
use beet_core::prelude::*;

/// Configuration for deploying `beet-cli` (wasm) to a Cloudflare Worker,
/// binding the [`R2BucketBlock`] it serves its release from by relation:
/// `<R2BucketBlock bx:ref="package" label="package" {(PackageStoreBlock, R2Binding("PACKAGE"))}/>`
/// beside `<CloudflareWorkerBlock label="site" {R2BucketRef($entity:package)}/>`.
/// The bucket is bound under its [`R2Binding`] as every other bucket of the
/// stack is.
///
/// The bucket is the stack's package store, which a native compute reads over
/// the S3 api: a deploy publishes the release into it ([`PackagePush`],
/// reaching it as the deploy token's pair, so this block declares object
/// write on the bucket it binds), then bakes the release, read through its
/// binding (`r2://PACKAGE`) and pinned to its cid, into the Worker's
/// `vars`, so the Worker boots it from `BEET_PACKAGE` exactly as a native
/// binary boots from `--package`.
///
/// The Worker's name composes through the ancestor [`Stack`] as a bucket's
/// does ([`worker_name`](Self::worker_name)), so each stage deploys its own
/// Worker over its own bucket and two stages share nothing.
///
/// The hosts it answers on are its [`DnsRecord`] children, as a box's are,
/// each a wrangler *custom domain* at the stage the record names: wrangler
/// creates the zone record and the edge certificate, so the name is served
/// over https with nothing else to declare. A Worker publishing none is
/// reachable only at its `workers.dev` host.
///
/// ```bsx
/// <CloudflareWorkerBlock label="site" {R2BucketRef($entity:package)}>
/// 	<DnsRecord authority="example.org" stage="prod"/>
/// 	<DnsRecord authority="dev.example.org" stage="dev"/>
/// </CloudflareWorkerBlock>
/// ```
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
	/// Plain `vars` injected into the Worker (non-secret), eg a deploy id.
	env_vars: Vec<Variable>,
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
	/// The beet checkout the Worker is built out of, as a `<NativeRuntime/>`
	/// names one, ie `../beet`, for a stack whose own checkout carries no beet
	/// crates. The current workspace when absent.
	#[set_with(unwrap_option, into)]
	workspace_dir: Option<SmolPath>,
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
			env_vars: Vec::new(),
			size_budget_mib: Self::SIZE_LIMIT_MIB,
			features: Vec::new(),
			workspace_dir: None,
		}
	}

	/// The Worker's name at the account, composed through the stack as every
	/// resource is, ie `beetmania--prod--site`; its `workers.dev` host is
	/// `<name>.<account-subdomain>.workers.dev`.
	pub fn worker_name(&self, stack: &ResolvedStack) -> String {
		stack.resource_name(self.label.clone())
	}

	/// The checkout holding the `beet-cli` the Worker is a build of.
	pub(crate) fn checkout(&self) -> AbsPath {
		self.workspace_dir
			.as_ref()
			.map(AbsPath::from_workspace)
			.unwrap_or_else(AbsPath::workspace_root)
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
}

impl Block for CloudflareWorkerBlock {
	fn label(&self) -> &SmolStr { &self.label }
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

	/// A host published by a box and by a Worker at one stage is refused at
	/// render, naming both, so its cutover is the record moving; one staged
	/// away from the stack's stage is not published by it, so it claims
	/// nothing.
	#[cfg(feature = "lightsail_block")]
	#[beet_core::test]
	fn refuses_a_host_published_twice() {
		let render = |stage: Option<StageName>| {
			let (scope, _dir) =
				RenderScope::test_render_zoned("example.org", move |parent| {
					let bucket = parent
						.spawn((
							R2BucketBlock::new("package")
								.with_accept_data_loss(true),
							PackageStoreBlock,
							CloudflareAccount::new("acct123"),
						))
						.id();
					parent.spawn((
						CloudflareWorkerBlock::new("site"),
						R2BucketRef(bucket),
						children![DnsRecord {
							authority: "example.org".into(),
							..default()
						}],
					));
					parent.spawn((LightsailBlock::default(), children![
						DnsRecord {
							authority: "example.org".into(),
							proxied: true,
							stage,
						}
					]));
				});
			scope.finish().map(|_| ())
		};
		render(None)
			.unwrap_err()
			.to_string()
			.xpect_contains("`example.org` is published twice at `dev`")
			.xpect_contains("`site`")
			.xpect_contains("`main-lightsail`");
		render(Some(StageName::parse("elsewhere").unwrap())).unwrap();
	}
}
