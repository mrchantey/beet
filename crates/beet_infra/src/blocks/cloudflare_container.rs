//! Cloudflare Containers deploy block.
//!
//! Unlike the AWS blocks, this is NOT a terraform [`Block`](crate::prelude::Block):
//! Cloudflare is provisioned with the `wrangler` CLI (first-class
//! `r2 bucket`/`deploy`/`delete`), not OpenTofu, so the block is a plain config
//! component the Cloudflare deploy actions read (mirroring how
//! [`BuildDockerImage`](crate::prelude::BuildDockerImage) reads its
//! sibling [`BuildDockerImage`](crate::prelude::BuildDockerImage)).
//!
//! The surface mirrors [`FargateBlock`](crate::prelude::FargateBlock) (a name,
//! a port, instance bounds, and an `env_vars` list) so an example toggles between
//! Fargate and Cloudflare Containers by swapping the block + the deploy action.
//! It deploys a release's native runtime, run in a container that reads the
//! release from R2 via [`S3Store::r2`](crate::prelude::S3Store).
use crate::prelude::*;
use beet_core::prelude::*;

/// Configuration for deploying a release's native runtime to Cloudflare
/// Containers.
///
/// A [`StoreBlock`] whose root is its bucket over R2's S3 api at the stack's
/// account, which the container reads as the R2 pair the fronting Worker
/// injects, and the package store of its stack ([`PackageStoreBlock`]): a
/// deploy publishes the release into it ([`PackagePush`], reaching it as the
/// deploy token's pair, so the block declares object write on its bucket)
/// and the container boots it pinned to its cid.
#[derive(Debug, Clone, Get, SetWith, Component, Reflect)]
#[reflect(Component, Default)]
#[require(
	PackageStoreBlock,
	CloudflareAccess = CloudflareAccess::new::<Self>(&[
		TokenPermission::BUCKET_ITEM_WRITE,
	])
	.with_bucket(|world, entity, _| {
		world.get::<Self>(entity).map(|block| block.bucket.clone())
	})
)]
#[component(immutable, on_insert = ErasedStoreBlock::on_insert::<Self>,
	on_remove = ErasedStoreBlock::on_remove
)]
pub struct CloudflareContainerBlock {
	/// Worker + container name; the deployed host is
	/// `<name>.<account-subdomain>.workers.dev`.
	name: SmolStr,
	/// R2 bucket the container reads the release from (created on deploy).
	bucket: SmolStr,
	/// Explicit port the container exposes and the fronting Worker proxies to.
	/// When `None`, resolved from `--port` / `BEET_PORT` or
	/// [`DEFAULT_HTTP_PORT`](beet_net::prelude::DEFAULT_HTTP_PORT) (8337) via
	/// [`runtime_port`](Self::runtime_port). Must match the served site's
	/// markup `HttpServer{port}` (the same default `beetmania` declares and
	/// `FargateBlock` uses).
	#[get(skip)]
	#[set_with(unwrap_option)]
	runtime_port: Option<u16>,
	/// Scale-to-zero idle timeout (eg `5m`): the container sleeps after this.
	sleep_after: SmolStr,
	/// Maximum concurrent container instances.
	max_instances: u32,
	/// Extra literal env injected into the container. The release is *not*
	/// env: the deploy action bakes its `--package` and `--package-cid` into
	/// the image `CMD`; only the R2 credentials (SDK convention) ride env.
	env_vars: Vec<Variable>,
	/// The route the container boots, trailing the `CMD`'s flags, for an entry
	/// whose root is a `CliServer` dispatcher (`serve`). Empty for an entry
	/// whose root is its server.
	#[set_with(into)]
	exec_route: SmolStr,
}

impl Default for CloudflareContainerBlock {
	fn default() -> Self {
		Self {
			name: "beet-container".into(),
			bucket: "beet-site".into(),
			runtime_port: None,
			sleep_after: "5m".into(),
			max_instances: 3,
			env_vars: Vec::new(),
			exec_route: default(),
		}
	}
}

impl CloudflareContainerBlock {
	/// Create a block for the given worker/container name.
	pub fn new(name: impl Into<SmolStr>) -> Self {
		Self {
			name: name.into(),
			..default()
		}
	}

	/// The resolved port the container exposes and the fronting Worker proxies
	/// to: the explicit [`runtime_port`](Self::with_runtime_port) if set, else
	/// `--port` / `BEET_PORT`, else
	/// [`DEFAULT_HTTP_PORT`](beet_net::prelude::DEFAULT_HTTP_PORT) (8337).
	pub fn runtime_port(&self) -> u16 {
		beet_net::prelude::resolve_server_port(self.runtime_port)
	}

	/// The deployed binary's argv config, baked into the image `CMD`: the
	/// release `served` pinned to its cid, constrained to the http transport.
	pub fn cmd_bootstrap(&self, served: &ServedRelease) -> BootstrapConfig {
		BootstrapConfig {
			server: Some(ServerFilter::new("http")),
			..served.bootstrap()
		}
	}

	/// The deployed binary's env config, rendered into the fronting Worker's
	/// `envVars`. `0.0.0.0` binds all interfaces: the Worker proxies to the
	/// container's own IP, so a localhost bind would be unreachable.
	pub fn runtime_bootstrap(&self) -> BootstrapConfig {
		BootstrapConfig {
			host: Some(core::net::Ipv4Addr::UNSPECIFIED.into()),
			..default()
		}
	}
}

impl Block for CloudflareContainerBlock {
	/// The Worker name: wrangler names are the account's, composed by nothing.
	fn label(&self) -> &SmolStr { &self.name }
}

impl StoreBlock for CloudflareContainerBlock {
	/// The bucket over R2's S3 api at the stack's account, as the container
	/// reads it.
	fn store_uri(&self, stack: &ResolvedStack) -> Result<StoreUri> {
		StoreUri::S3 {
			name: self.bucket.clone(),
			path_prefix: None,
			endpoint: Some(stack.cloudflare_account()?.r2_endpoint().into()),
			region: None,
			profile: None,
		}
		.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// The image `CMD` is a real JSON array carrying the argv channel, the
	/// release pinned to its cid and the transport selection, then the route
	/// the entry boots, with no `--path=/` workaround (an empty boot path
	/// already opens `/`).
	#[beet_core::test]
	async fn renders_cmd_json() {
		let block = CloudflareContainerBlock::new("beet-hello")
			.with_exec_route("serve");
		let served = ServedRelease::test_at(
			StoreUri::parse(
				"s3://beet-site?endpoint=https://acc.r2.cloudflarestorage.com",
			)
			.unwrap(),
		)
		.await;
		block
			.cmd_bootstrap(&served)
			.to_cmd_json("/app", block.exec_route())
			.unwrap()
			.xpect_eq(format!(
				r#"["/app", "--package=at://did:web:localhost/todos@1.0.0?pds=s3://beet-site?endpoint=https://acc.r2.cloudflarestorage.com", "--package-cid={}", "--server=http", "serve"]"#,
				served.record().cid
			));
	}

	/// The Worker's `envVars` carry the bind host under the name the runtime
	/// parses, and never a secret (those read from `this.env`).
	#[beet_core::test]
	fn renders_worker_env() {
		CloudflareContainerBlock::default()
			.runtime_bootstrap()
			.to_env()
			.xpect_eq(vec![(
				SmolStr::from("BEET_HOST"),
				SmolStr::from("0.0.0.0"),
			)]);
	}
}
