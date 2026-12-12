//! The step that makes a Lightsail box run the release its stage serves.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// `<LightsailRelease/>`: make the running box serve the release its stage
/// serves ([`ServedRelease`]), the one this launch's [`PackagePush`]
/// published or its rollback moved `latest` to.
///
/// The counterpart to [`LightsailBlock::build_user_data`] rendering machine
/// config only. Because the box's cloud-init never names a release, terraform
/// has no reason to replace the instance on a code-only deploy, and nothing in
/// the apply moves the running process onto the new release either. This step
/// closes that gap: it writes the box's bootstrap pointer into its machine
/// bucket ([`LightsailBlock::release_pointer`]), then reaches the box over the
/// management sshd and rolls the unit onto it, proving the running process
/// carries the release's cid, which its launch refuses to run without.
///
/// Declared after the full `<TofuApply/>`, which creates the machine bucket
/// on a first deploy and the box on a rebuild, so it resolves the stack (for
/// the tofu outputs) and the [`LightsailBlock`] (for the management port, the
/// unit name and its runtime) by ancestry. A content change is a release like
/// any other, so a `sync` runs this too and never a bare restart.
///
/// Idempotent, and cheap when there is nothing to do: a box that was just
/// replaced already pulled this release at boot, so the script confirms and
/// returns rather than bouncing a healthy unit.
#[action]
#[derive(Debug, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn LightsailRelease(
	/// How long to wait at each gate: for ssh to answer, for the unit to
	/// appear, and for it to come up serving this release. Generous by
	/// default: a freshly replaced box is still installing Caddy and the
	/// CloudWatch agent when the deploy arrives.
	#[field(default = Duration::from_secs(300))]
	timeout: Duration,
	/// The gap between attempts, at every gate `timeout` bounds.
	#[field(default = Duration::from_secs(5))]
	poll: Duration,
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	LightsailRelease { timeout, poll }.roll(&cx.caller).await?;
	Pass(cx.input).xok()
}

impl LightsailRelease {
	/// Point the box of `caller`'s stack at the release its stage serves and
	/// roll its unit onto it, the step's whole work, which a rollback runs
	/// too.
	///
	/// ## Errors
	/// Errors when the stage serves no release, the pointer cannot be
	/// written, or the box never serves it.
	pub async fn roll(&self, caller: &AsyncEntity) -> Result {
		let served = ServedRelease::ensure(caller).await?.ok_or_else(|| {
			bevyhow!(
				"the stack's package store serves no release, so there is \
				 nothing for the box to run: declare a `<PackagePush/>` \
				 before this step"
			)
		})?;
		let backend = terra::Project::resolve_backend(caller).await?;
		let (project, block, store) = caller
			.with_world(move |world, entity| -> Result<_> {
				let project =
					terra::Project::resolve_in(world, entity, backend)?;
				let (block, store) =
					world.with_state::<ReleaseQuery, _>(|query| {
						query.resolve(entity)
					})?;
				(project, block, store).xok()
			})
			.await??;

		// the pointer first, so a box restarting for any reason runs this
		// release
		let machine = StoreUri::S3 {
			name: block.machine_bucket(project.stack()).into(),
			path_prefix: None,
			endpoint: None,
			region: Some(project.stack().aws_region()?.clone()),
			profile: None,
		};
		BlobStore::from_uri(&machine)?
			.insert(
				&FwdPath::new(LightsailBlock::RELEASE_POINTER)?,
				block.release_pointer(&served)?,
			)
			.await?;
		info!("pointed {machine} at {}", served.describe());

		let script = block.release_script(
			project.stack(),
			&served.record().cid,
			self.timeout,
			self.poll,
		);
		run_gate_script(
			&project,
			&block,
			&store,
			"release",
			script,
			self.timeout,
			self.poll,
		)
		.await
	}
}

/// scp `script` to the box's management sshd and run it as root, narrating its
/// stderr through the log and reporting the release it converged on.
async fn run_gate_script(
	project: &terra::Project,
	block: &LightsailBlock,
	store: &SecretStore,
	name: &str,
	script: String,
	timeout: Duration,
	poll: Duration,
) -> Result<()> {
	let connection =
		SshConnection::to(project, store, block.ssh_host(project.stack()))
			.await?;
	connection.wait_for_ready(timeout, poll).await?;

	// the script is a file rather than an argv token: it carries quotes, globs
	// and newlines that would have to survive two shells to arrive intact.
	let local_path = project.work_dir()?.join(format!("{name}.sh"));
	fs_ext::write_async(&local_path, script.as_bytes()).await?;
	// the ssh user's home dir, not /tmp: a predictable world-writable path is
	// a symlink-planting target, and root runs this script
	let remote_path = format!("beet-{name}.sh");
	connection.scp_to(&local_path, &remote_path).await?;

	// `-n`: the ssh side is `BatchMode`, so a sudo that wanted a password would
	// hang the deploy on a prompt nobody can answer
	let output = connection
		.run_command(&format!("sudo -n bash ./{remote_path}"))
		.await?;
	// the script narrates on stderr and prints the release it converged on
	for line in String::from_utf8_lossy(&output.stderr).lines() {
		info!("{line}");
	}
	info!(
		"{} is serving release {}",
		connection.address(),
		String::from_utf8_lossy(&output.stdout).trim()
	);
	Ok(())
}

/// The deploy tree the release reads: the single [`LightsailBlock`] declared
/// under the stack and the stack's secret store.
#[derive(SystemParam)]
struct ReleaseQuery<'w, 's> {
	stacks: StackQuery<'w, 's>,
	blocks: Query<'w, 's, &'static LightsailBlock>,
	records: DnsRecords<'w, 's>,
}

impl ReleaseQuery<'_, '_> {
	/// The box to drive (the project to read outputs from comes from a
	/// [`RenderScope`] render) and the stack's secret store. Several blocks
	/// under one stack is an error rather than a guess: they would have
	/// different management ports and different units.
	fn resolve(&self, entity: Entity) -> Result<(LightsailBlock, SecretStore)> {
		let tag = "<LightsailRelease/>";
		let mut blocks =
			self.stacks
				.declared(entity)?
				.into_iter()
				.filter_map(|child| {
					self.blocks.get(child).ok().map(|block| (child, block))
				});
		let (block_entity, block) = blocks.next().ok_or_else(|| {
			bevyhow!(
				"{tag} found no LightsailBlock under its stack, \
				so there is no box to drive"
			)
		})?;
		if blocks.next().is_some() {
			bevybail!(
				"{tag} found several LightsailBlocks under its stack, \
				so it cannot tell which box to drive"
			);
		}
		(
			block.published(&self.records, block_entity)?,
			self.stacks.secret_store(entity)?,
		)
			.xok()
	}
}
