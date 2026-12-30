//! Serving a Worker under a local `wrangler dev`, as a deploy would.
use super::cloudflare::*;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// `<WranglerDevServe/>`: serve the stack's [`CloudflareWorkerBlock`] under a
/// local `wrangler dev`, booting the release its package store serves, until
/// the dev server exits. The deploy without the upload: the same build, the
/// same `wrangler.jsonc` with the release pinned to its cid in its `vars`,
/// and the bucket's objects loaded into the dev server's own bucket from the
/// directory a push beneath a [`WranglerDev`] wrote, so the Worker reads the
/// release through its binding as a deployed one does. Declare it after the
/// [`PackagePush`], beneath the [`WranglerDev`]:
///
/// ```bsx
/// <Route path="local" {(ExchangeSequence, WranglerDev)}>
/// 	<PackagePush package="examples/beetmania"/>
/// 	<WranglerDevServe/>
/// </Route>
/// ```
///
/// The dev server's state (each object's tables) persists in the Worker's
/// project directory between runs, as the bucket does in its own.
#[action]
#[derive(Debug, Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn WranglerDevServe(
	/// The port the dev server listens on.
	#[param]
	port: Option<u16>,
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let port = port.unwrap_or(WranglerDevServe::PORT);
	let served = served_or_err(&cx).await?;
	let project = WorkerProject::resolve(&cx).await?;
	let artifacts = WorkerArtifacts::build(project.block()).await?;
	artifacts.check_budget(project.block())?;
	info!("built worker: {artifacts}");
	let dir = project.write()?;
	// held until the dev server exits, then removed
	let _secrets = project.secrets().write_dev(&dir)?;

	// the dev server binds the bucket before it answers, so fill it once the
	// explorer lists it, ahead of the Worker's first request
	let mut child = ChildProcess::new("wrangler")
		.with_args(["dev", "--local", "--port", &port.to_string()])
		.with_cwd(dir)
		.spawn()?;
	let origin = Url::parse(format!("http://localhost:{port}"))?;
	let bucket = R2LocalStore::new(origin.clone(), project.bucket().clone());
	if let Err(err) = WranglerDevServe::load(&mut child, &project, bucket).await
	{
		// `wrangler` is a wrapper, whose own process a plain kill leaves serving
		child.terminate(WranglerDevServe::GRACE).await?;
		return Err(err);
	}
	info!("serving {} at {origin}", served.describe());

	let status = child.status().await?;
	if !status.success() {
		bevybail!("wrangler dev exited with {status}");
	}
	Pass(cx.input).xok()
}

impl WranglerDevServe {
	/// The port `wrangler dev` listens on by default.
	pub const PORT: u16 = 8787;

	/// How long the dev server has to bind its bucket.
	const READY: Duration = Duration::from_secs(60);

	/// How long the dev server has to stop once told to.
	const GRACE: Duration = Duration::from_secs(10);

	/// Fill the dev server's `bucket` once it is ready with what a push wrote,
	/// but for a file longer than it takes: a native runtime a deploy from this
	/// checkout shipped, which no Worker runs.
	async fn load(
		child: &mut ChildHandle,
		project: &WorkerProject,
		bucket: R2LocalStore,
	) -> Result {
		Self::ready(child, &bucket).await?;
		let pushed = BlobStore::new(FsStore::new(WranglerDev::bucket_dir(
			project.bucket(),
		)?));
		let filter = Self::loadable(&pushed).await?;
		let report = BlobSync::new(pushed, BlobStore::new(bucket))
			.with_delete(true)
			.with_filter(filter)
			.run()
			.await?;
		info!("loaded the local bucket `{}`: {report}", project.bucket());
		OK
	}

	/// The files of `pushed` a local bucket takes, each longer one left out and
	/// named.
	async fn loadable(pushed: &BlobStore) -> Result<GlobFilter> {
		let mut filter = GlobFilter::default();
		for (path, stat) in pushed.list_stats().await? {
			if stat.size > R2LocalStore::MAX_FILE {
				warn!(
					"left out of the local bucket, too long for it: `{path}`"
				);
				filter = filter.with_exclude(path.as_str());
			}
		}
		filter.xok()
	}

	/// Wait for the dev server to list `bucket`, refused when it exits
	/// first or takes longer than [`READY`](Self::READY).
	async fn ready(child: &mut ChildHandle, bucket: &R2LocalStore) -> Result {
		let start = Instant::now();
		loop {
			if let Some(status) = child.try_status()? {
				bevybail!("wrangler dev exited with {status} before serving");
			}
			if bucket.store_exists().await.unwrap_or(false) {
				return Ok(());
			}
			if start.elapsed() > Self::READY {
				bevybail!(
					"wrangler dev bound no `{}` within {:?}",
					bucket.describe(),
					Self::READY
				);
			}
			time_ext::sleep_millis(250).await;
		}
	}
}
