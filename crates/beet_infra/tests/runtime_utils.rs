//! The lifecycle every compute's live suite runs: a test package deployed,
//! changed and deployed again, rolled back and forward through the stack's
//! own verbs, then destroyed.
// each suite including this module uses the one lifecycle
#![allow(dead_code)]

beet_core::test_main!();

use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_infra::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;

pub const MARKER_V1: &str = "test-v1";
pub const MARKER_V2: &str = "test-v2";

/// Initialize the test logger, ignoring the error if already set.
/// Multiple ignored tests can share a process (eg `--ignored`), so the
/// global logger may already be initialized by a prior test.
pub fn init_logger() { pretty_env_logger::try_init().ok(); }

/// A package in a temp dir under the workspace, so a step names it
/// workspace relative: an entry serving its marker at `/` and `/version`,
/// declaring one `linux-x64` runtime, the build every compute runs.
pub struct TestPackage {
	_dir: TempDir,
	/// The package's directory.
	pub path: WsPath,
	name: &'static str,
	features: &'static [&'static str],
}

impl TestPackage {
	/// An empty package named `name`, its runtime built with `features`.
	pub fn new(name: &'static str, features: &'static [&'static str]) -> Self {
		let dir = TempDir::new_ws().unwrap();
		let path = dir.path().join(name).into_ws_path().unwrap();
		Self {
			_dir: dir,
			path,
			name,
			features,
		}
	}

	/// Write the package at `version`, serving `marker`.
	pub fn write(&self, version: &str, marker: &str) {
		let dir = self.path.clone().into_abs();
		let features = self
			.features
			.iter()
			.map(|feature| format!("\"{feature}\""))
			.collect::<Vec<_>>()
			.join(", ");
		fs_ext::write(
			dir.join("main.bsx"),
			format!(
				r#"<Package name="{name}" version="{version}">
	<Runtime name="server" platform="linux-x64" features={{[{features}]}}/>
</Package>
<CliServer always=true {{CallOnReady}}>
	<Router>
		<Route path="serve" {{HttpServer}}>
			<Router>
				<Status/>
				<RoutesFolder src="routes"/>
			</Router>
		</Route>
	</Router>
</CliServer>
"#,
				name = self.name
			),
		)
		.unwrap();
		// bsx pages, which every build parses, where markdown needs the
		// parser a lean test build may not have
		for page in ["index.bsx", "version.bsx"] {
			fs_ext::write(
				dir.join("routes").join(page),
				format!("<p>{marker}</p>\n"),
			)
			.unwrap();
		}
	}
}

/// The identity + launch pair every lifecycle step threads through.
pub struct TestDeploy {
	/// The declaration, which is what a world spawns so descendants resolve it
	/// by ancestry.
	pub stack: Stack,
	pub deployment: Deployment,
}

impl TestDeploy {
	/// A first deploy of `name`, pinned to the region the live tests use.
	/// A throwaway stack, so its state is plaintext: the test needs no
	/// passphrase record to run.
	pub fn new(name: &str) -> Self {
		Self {
			stack: Stack::new(StackName::parse(name).unwrap())
				.with_state_passphrase(None),
			deployment: Deployment::default(),
		}
	}

	/// The region the live tests pin.
	pub const AWS_REGION: &'static str = "us-west-2";

	/// The stack root a test spawns: the stack with the region the live tests
	/// pin declared beside it.
	pub fn root(&self) -> (Stack, AwsRegion) {
		(self.stack.clone(), AwsRegion::new(Self::AWS_REGION))
	}

	/// The composed identity, ie what a name resolves against outside a world.
	pub fn resolved(&self) -> ResolvedStack {
		self.stack
			.resolve(&RuntimeConfig::default())
			.with_aws_region(Self::AWS_REGION)
	}

	/// The stack's package store, the public repo every release lands in.
	pub fn package_store(&self) -> StoreUri {
		ErasedStoreBlock::new(&S3BucketBlock::new("package"), &self.resolved())
			.unwrap()
			.root()
			.clone()
	}

	/// Run `steps`, one step or a nested sequence, under the stack beside
	/// `block` and the package store.
	pub async fn run(&self, block: impl Bundle, steps: impl Bundle) -> Result {
		// the router's parsers, so the push compiles the package's markdown
		// routes into scenes as a deploy from the cli does
		(AsyncPlugin, BootstrapPlugin, RouterPlugin, InfraPlugin)
			.into_world()
			.xtap(|world| world.insert_resource(self.deployment.clone()))
			.spawn((self.root(), ExchangeSequence, children![
				block,
				package_store_block(),
				steps
			]))
			.exchange(Request::get(""))
			.await
			.into_result()
			.await?;
		Ok(())
	}

	/// Run the stack verb `verb` (a [`Rollback`], a [`Rollforward`]) beside
	/// `block` and the package store, as the stack's route would.
	pub async fn verb(&self, block: impl Bundle, verb: impl Bundle) -> Result {
		let mut world =
			(AsyncPlugin, BootstrapPlugin, RouterPlugin, InfraPlugin)
				.into_world()
				.xtap(|world| world.insert_resource(self.deployment.clone()));
		let root = world
			.spawn((self.root(), children![block, package_store_block()]))
			.id();
		let answer = world
			.spawn((verb, ChildOf(root)))
			.call::<Request, String>(Request::get(""))
			.await?;
		info!("{answer}");
		Ok(())
	}

	/// Build the terraform project for `block` deployed beside the package
	/// store, rendered through the same [`DeployRender`] schedule the deploy
	/// runs, booting the release the store serves.
	pub async fn project(&self, block: impl Bundle) -> Result<terra::Project> {
		let mut world = InfraPlugin.into_world();
		world.insert_resource(self.deployment.clone());
		world.init_resource::<RuntimeConfig>();
		let root = world
			.spawn(self.root())
			.with_children(|parent| {
				parent.spawn(block);
				parent.spawn(package_store_block());
			})
			.id();
		if let Some(served) = ServedRelease::read(&PackageStoreReach::of_uri(
			self.package_store(),
		)?)
		.await?
		{
			let decl = world
				.query_filtered::<Entity, With<PackageStoreBlock>>()
				.single(&world)?;
			world.entity_mut(decl).insert(served);
		}
		RenderScope::render(&mut world, root)?
			.resolve_project()
			.await
	}

	/// Assert the stage serves `version`.
	pub async fn verify_served(&self, version: &str) -> Result {
		let served = ServedRelease::read(&PackageStoreReach::of_uri(
			self.package_store(),
		)?)
		.await?
		.ok_or_else(|| bevyhow!("the stage serves nothing"))?;
		served.package().version.to_string().xpect_eq(version);
		info!("the stage serves {}", served.describe());
		Ok(())
	}

	/// Destroy the stack and remove its package store, a best-effort sweep
	/// of what an interrupted run left behind.
	pub async fn cleanup(&self, block: impl Bundle) {
		if let Ok(project) = self.project(block).await {
			project.tofu_destroy(true).await.ok();
		}
		if let Ok(store) = BlobStore::from_uri(&self.package_store()) {
			store.store_remove().await.ok();
		}
	}
}

/// The package store declaration every test stack carries.
pub fn package_store_block() -> impl Bundle {
	(S3BucketBlock::new("package"), PackageStoreBlock)
}

/// One compute's whole lifecycle against a real account: the package at
/// `1.0.0` deployed and served, changed to `1.1.0` and deployed again,
/// rolled back to `1.0.0` and forward to `1.1.0` through the stack's own
/// verbs, each verified live at `url` (read off the stack's output `output`),
/// then destroyed. `deploy` is the steps after the push, `block` the compute.
pub async fn lifecycle<B: Bundle, S: Bundle>(
	name: &str,
	package: &TestPackage,
	block: impl Fn() -> B,
	deploy: impl Fn(&WsPath) -> S,
	output: &str,
	url: impl Fn(&str) -> String,
) {
	init_logger();
	let test_deploy = TestDeploy::new(name);
	test_deploy.cleanup(block()).await;
	let live = async |marker: &str| {
		let project = test_deploy.project(block()).await.unwrap();
		let address = project.output(output).await.unwrap();
		verify_live(&url(&address), marker, 40, 10).await.unwrap();
		address
	};

	for (version, marker) in [("1.0.0", MARKER_V1), ("1.1.0", MARKER_V2)] {
		info!("deploying {version}");
		package.write(version, marker);
		test_deploy
			.run(block(), deploy(&package.path))
			.await
			.unwrap();
		test_deploy.verify_served(version).await.unwrap();
		live(marker).await;
	}

	info!("rolling back");
	test_deploy.verb(block(), Rollback).await.unwrap();
	test_deploy.verify_served("1.0.0").await.unwrap();
	live(MARKER_V1).await;

	info!("rolling forward");
	test_deploy.verb(block(), Rollforward).await.unwrap();
	test_deploy.verify_served("1.1.0").await.unwrap();
	let address = live(MARKER_V2).await;

	info!("destroying");
	test_deploy
		.project(block())
		.await
		.unwrap()
		.tofu_destroy(false)
		.await
		.unwrap();
	verify_dead(&url(&address), 30, 10, 10).await.unwrap();
	test_deploy.cleanup(block()).await;
}

/// Tear down whatever a failed lifecycle of `name` left standing, its stack
/// and its package store.
pub async fn teardown(name: &str, block: impl Bundle) {
	init_logger();
	TestDeploy::new(name).cleanup(block).await;
}

/// Verify the deployed endpoint returns the expected version marker.
/// Retries with a fixed sleep.
pub async fn verify_live(
	url: &str,
	expected: &str,
	max_attempts: u32,
	sleep_secs: u64,
) -> Result {
	let mut last_err = bevyhow!("no attempts made");
	for attempt in 0..max_attempts {
		match Request::get(url).send().await {
			Ok(res) if res.status().is_success() => {
				let body = res.text().await?;
				if body.contains(expected) {
					info!("verified: {expected} (attempt {attempt})");
					return Ok(());
				}
				last_err = bevyhow!("expected '{expected}' but got '{body}'");
			}
			Ok(res) => {
				last_err = bevyhow!("HTTP {}", res.status());
			}
			Err(err) => {
				last_err = err;
			}
		}
		time_ext::sleep(Duration::from_secs(sleep_secs)).await;
	}
	Err(last_err)
}

/// Verify the endpoint is no longer reachable after destroy.
pub async fn verify_dead(
	url: &str,
	initial_wait_secs: u64,
	max_attempts: u32,
	sleep_secs: u64,
) -> Result {
	time_ext::sleep(Duration::from_secs(initial_wait_secs)).await;
	for _ in 0..max_attempts {
		match Request::get(url).send().await {
			Err(_) => return Ok(()),
			Ok(res) if !res.status().is_success() => return Ok(()),
			Ok(_) => {}
		}
		time_ext::sleep(Duration::from_secs(sleep_secs)).await;
	}
	bevybail!("endpoint still reachable after destroy")
}
