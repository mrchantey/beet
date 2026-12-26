//! `<stack>/deploy` and `<stack>/deploy --elevated`: the deploy and destroy
//! routes' shell, gated by the package's deploy credentials.

use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;
use std::sync::Arc;

/// Request params every gated deploy and destroy route takes beside its own,
/// declared by [`DeployGate`] at route reach from [`InfraPlugin`].
#[derive(Reflect)]
pub(crate) struct ElevationParams {
	/// Deploy elevated: ask for the human factor of each provider whose deploy
	/// credential needs it, bring the credentials in line with the
	/// declarations, run the deploy with temporary stronger credentials and
	/// delete them. What a plain deploy that cannot proceed names.
	elevated: bool,
	/// With `--elevated`, replace every declared deploy credential's value
	/// even when it is current: the roll.
	roll: bool,
	/// Report what each deploy credential would become and whether this deploy
	/// needs `--elevated`, running nothing and asking for nothing.
	dry_run: bool,
}

/// The shell of a stack's `deploy` and `destroy` routes, which
/// `<DeployRoutes/>` puts on both: the group runs through
/// [`ExchangeGroup::run`] once the package's deploy credentials
/// ([`DeployCredential`]) allow it.
///
/// A package's verb across its stacks, a [`RouteMatrix`] verb whose every
/// target is gated, carries one too, which [`InfraPlugin`] puts in front of
/// it once the targets resolve ([`RouteMatrixResolved`]): one assessment of
/// every stack it lists, one refusal naming each stack's reasons, at most one
/// human factor per provider, and then each target's own run past its own
/// gate, in the listed order. A verb mixing gated and ungated targets fails
/// the load, since half a gate is none.
///
/// - **`deploy`** never asks a person for anything. Before its first step it
///   asks every declared credential whether the sealed one holds what the
///   declarations need, and plans the verb it gates against the stack's state
///   (no refresh and no lock, a few seconds), for a change no stored
///   credential may make, the last resources of a provider the stack no
///   longer declares included: the apply's plan
///   for a `deploy`, the destroy's for a `destroy`, so a teardown is judged on
///   the deletions it makes. Either answer refuses the run before anything is
///   written, naming every reason and the command with `--elevated`.
/// - **`deploy --elevated`** asks only for the human factor of each provider
///   that needs one (a stale credential, a protected change, `--roll`),
///   converges those credentials, and runs the deploy as this launch in a
///   child that loads the credentials just sealed, with whatever temporary
///   credential a protected change needs in its environment, deleted once it
///   exits however it exits. With nothing to elevate it deploys as it would
///   plainly.
/// - **`--dry-run`** reports, asking for nothing, what each credential would
///   become and whether this deploy needs `--elevated`.
/// - **Any of the three** refuses a launch running as a credential the package
///   seals with its grants while the entry declares none for it, since
///   nothing would check what it holds, and a launch declaring a credential
///   whose sealed record another entry owns, since a secrets document holding
///   a deploy credential belongs to exactly one entry.
///
/// No provider is named here: each declared credential answers for itself, so
/// a provider added to an entry adds a credential to the same two commands.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub enum DeployGate {
	/// Gates the verb that converges the stack, assessing the apply's plan.
	#[default]
	Deploy,
	/// Gates the verb that tears the stack down, assessing the destroy's
	/// plan: a `delete` for every resource the state holds, so a protected
	/// removal is what it looks for rather than a change the declarations
	/// made.
	Destroy,
}

/// What a gated route runs once its [`DeployGate`] lets a request through:
/// the route's own work, which the gate's overload stands in front of.
#[derive(Clone, Component)]
pub struct GatePass(Action<Request, Response>);

impl GatePass {
	/// Run `cx.caller`'s pass.
	async fn run(cx: ActionContext<Request>) -> Result<Response> {
		let pass = cx.caller.get(|pass: &GatePass| pass.0.clone()).await?;
		cx.caller.call_detached(pass, cx.input).await
	}
}

/// What one credential answered for this run.
struct Assessed {
	credential: DeployCredential,
	status: CredentialStatus,
	/// Why each planned change it protects needs elevation.
	protected: Vec<String>,
}

impl Assessed {
	/// Whether this credential has to be elevated for the run to proceed.
	fn blocks(&self) -> bool {
		!self.status.stale.is_empty() || !self.protected.is_empty()
	}

	/// Whether an elevated run elevates this credential: it blocks, something
	/// is due, or `roll` replaces every needed one.
	fn elevates(&self, roll: bool) -> bool {
		self.blocks()
			|| !self.status.due.is_empty()
			|| (roll && self.status.needed)
	}

	/// Every reason it blocks.
	fn reasons(&self) -> impl Iterator<Item = &String> {
		self.status.stale.iter().chain(self.protected.iter())
	}

	/// What blocks nothing: what is due, then what is only said.
	fn remarks(&self) -> impl Iterator<Item = &String> {
		self.status.due.iter().chain(self.status.notes.iter())
	}
}

impl DeployGate {
	/// The params a refusal and an elevated run strip from the request they
	/// relay or re-run, under either spelling a request may carry them.
	const OWN_PARAMS: [&'static str; 3] = ["elevated", "roll", "dry_run"];

	/// This gate in front of `pass`: the gate, the overload the route
	/// dispatches through in place of its own, and what it runs once it lets
	/// a request through.
	pub fn guard(self, pass: Action<Request, Response>) -> impl Bundle {
		(
			self,
			ExchangeOverload::new(Action::new_async(Self::dispatch)),
			GatePass(pass),
		)
	}

	async fn dispatch(cx: ActionContext<Request>) -> Result<Response> {
		let params = cx.input.parse_params::<ElevationParams>()?;
		// what this route takes, so a command line rebuilt from the request
		// repeats no param nothing reads, ie a typo
		let declared = cx
			.caller
			.with_state::<ParamsQuery, _>(|entity, query| query.of(entity))
			.await??;
		let stacks = Self::stacks(&cx.caller).await?;
		let assessed = cx
			.caller
			.get_cloned::<Self>()
			.await?
			.assess(&cx.caller, &cx.input, &stacks)
			.await?;
		for note in assessed.iter().flat_map(Assessed::remarks) {
			info!("{note}");
		}
		let relay = Self::relay(
			Self::program(cx.caller.world()).await,
			BootstrapConfig::get(),
			&cx.input,
			&declared,
		);
		if params.dry_run {
			return Response::ok_text(
				Self::dry_run(&cx.caller, &relay, &stacks, &assessed).await?,
			)
			.xok();
		}
		let blocking = assessed.iter().any(Assessed::blocks);
		match (params.elevated, blocking) {
			(false, false) => GatePass::run(cx).await,
			(false, true) => Err(Self::refusal(&relay, &assessed)),
			(true, _) => {
				Self::run_elevated(cx, &declared, relay, assessed, params.roll)
					.await
			}
		}
	}

	/// A gated matrix verb's pass: each target's own pass, in the listed
	/// order, since this gate already assessed every stack they deploy.
	async fn run_matrix(cx: ActionContext<Request>) -> Result<Response> {
		RouteMatrixStep::run_through(cx, Action::new_async(GatePass::run)).await
	}

	/// The stacks this route deploys, each by the route entity it resolves
	/// from: a stack's own route unlabelled, or each target of a matrix verb
	/// labelled by its namespace, in the listed order.
	async fn stacks(
		caller: &AsyncEntity,
	) -> Result<Vec<(Option<SmolStr>, AsyncEntity)>> {
		let targets = caller
			.with_state::<Query<&RouteMatrixStep>, _>(|entity, steps| {
				steps.get(entity).ok().map(|step| step.targets.clone())
			})
			.await?;
		match targets {
			Some(targets) => targets
				.into_iter()
				.map(|target| {
					(
						target.path.first().cloned(),
						caller.world().entity(target.entity),
					)
				})
				.collect(),
			None => vec![(None, caller.clone())],
		}
		.xok()
	}

	/// Refuse a launch that runs as a deploy credential the package seals (a
	/// record carrying its [grants](DeployCredential::GRANTS)) while declaring
	/// none for it: nothing would compare what it holds with what the stacks
	/// need, so a gap would surface mid-apply as the provider's denial, after
	/// part of the deploy was written. A launch running as another value is the
	/// provider's to judge, as it is for a declared credential.
	async fn refuse_undeclared(
		caller: &AsyncEntity,
		credentials: &[DeployCredential],
	) -> Result {
		let declared = credentials
			.iter()
			.flat_map(|credential| credential.records().iter().copied())
			.collect::<HashSet<_>>();
		let undeclared = caller
			.with_world(move |world, _| {
				world
					.query::<&OpenSecrets>()
					.iter(world)
					.flat_map(|opened| opened.secrets.values())
					.filter(|secret| {
						secret
							.record
							.metadata
							.contains_key(DeployCredential::GRANTS)
							&& !declared.contains(secret.name.as_str())
					})
					.cloned()
					.collect::<Vec<_>>()
			})
			.await?
			.into_iter()
			.filter(|secret| {
				env_ext::var(&secret.name)
					.is_ok_and(|value| value == secret.value.expose())
			})
			.map(|secret| {
				let what = secret
					.record
					.note
					.as_deref()
					.and_then(|note| note.split(':').next())
					.unwrap_or("a deploy credential")
					.to_string();
				format!("`{}` ({what})", secret.name)
			})
			.collect::<Vec<_>>();
		if undeclared.is_empty() {
			return OK;
		}
		bevybail!(
			"this deploy runs as {}, which the package seals with the grants it \
			holds, and this entry declares no deploy credential for it, so \
			nothing checks that it holds what these stacks need before the \
			provider refuses mid-apply: declare that provider's deploy \
			credential at the entry's root, beside `<Secrets/>`",
			undeclared.join(" and ")
		)
	}

	/// Refuse a launch whose entry declares a credential whose sealed identity
	/// record names another entry as its owner ([`DeployCredential::ENTRY`]):
	/// a document holding a deploy credential belongs to exactly one entry, so
	/// converging or deploying as another's would lower its grants from the
	/// wrong stacks. A record naming no owner was sealed before records named
	/// one, and the next converge names this entry.
	async fn refuse_foreign(
		caller: &AsyncEntity,
		credentials: &[DeployCredential],
	) -> Result {
		let entry = DeployCredential::entry(caller).await?;
		let mut foreign = Vec::new();
		for credential in credentials {
			let Some(record) = credential.records().first().copied() else {
				continue;
			};
			let Some(sealed) = DeployCredential::sealed(caller, record).await
			else {
				continue;
			};
			if let Some(owner) = DeployCredential::owner(&sealed)
				&& *owner != entry
			{
				foreign.push(format!(
					"the {} credential's `{record}` belongs to the `{owner}` \
					entry",
					credential.id()
				));
			}
		}
		if foreign.is_empty() {
			return OK;
		}
		let document = SecretsHandle::resolve(caller, None)
			.await
			.map(|handle| handle.describe())
			.unwrap_or_else(|_| "the loaded secrets document".into());
		bevybail!(
			"this entry, `{entry}`, declares deploy credentials it does not \
			own: {} in {document}. A secrets document holding a deploy \
			credential belongs to exactly one entry, so give this entry its \
			own document (`<Secrets/>` beside its `main.bsx`)",
			foreign.join(", ")
		)
	}

	/// Ask every declared credential where it stands, once, and plan the
	/// gated verb on each of `stacks` that declares a resource, each change
	/// judged by the held credentials guarding its type ([`Self::protect`]); a
	/// plan a stale credential cannot run counts as protected
	/// ([`Self::unplanned`]).
	async fn assess(
		self,
		caller: &AsyncEntity,
		input: &Request,
		stacks: &[(Option<SmolStr>, AsyncEntity)],
	) -> Result<Vec<Assessed>> {
		let credentials = caller
			.with_state::<DeployCredentialQuery, _>(|_, query| query.all())
			.await??;
		Self::refuse_undeclared(caller, &credentials).await?;
		Self::refuse_foreign(caller, &credentials).await?;
		let mut assessed = Vec::new();
		// only a credential held sealed is held to what a stored one may do:
		// one passed for the command is the provider's to judge
		let mut held = Vec::new();
		for credential in credentials {
			let mut status = credential.status(caller).await?;
			match credential.holding(caller).await? {
				Holding::Sealed if status.needed => held.push(assessed.len()),
				// running as another credential, the sealed one's
				// shortcomings are worth saying and block nothing
				Holding::Another => {
					status.notes.extend(status.stale.drain(..).map(|reason| {
						format!("{reason}, though this launch runs as another")
					}))
				}
				_ => {}
			}
			assessed.push(Assessed {
				credential,
				status,
				protected: Vec::new(),
			});
		}
		if held.is_empty() {
			return assessed.xok();
		}
		for (label, stack) in stacks {
			// a project that cannot resolve (its state backend unreachable
			// as no credential at all) is a plan that failed, its declared
			// types unknown, so every held credential guards it
			let project = match terra::Project::resolve(stack).await {
				Ok(project) => project,
				Err(err) => {
					Self::unplanned(
						&mut assessed,
						&held,
						label.as_deref(),
						err,
					)?;
					continue;
				}
			};
			let declared = project.config().declared_types();
			// nothing declared, nothing planned
			if declared.is_empty() {
				continue;
			}
			let guarding = held
				.iter()
				.copied()
				.filter(|index| {
					declared
						.iter()
						.any(|kind| assessed[*index].credential.guards(kind))
				})
				.collect::<Vec<_>>();
			let changes = match self.planned_changes(&project, input).await {
				Ok(changes) => changes,
				Err(err) => {
					Self::unplanned(
						&mut assessed,
						&guarding,
						label.as_deref(),
						err,
					)?;
					continue;
				}
			};
			for change in changes {
				// the plan the gate judged, so a dry run shows it whole
				info!(
					"{}planned: {} `{}`",
					label
						.as_deref()
						.map(|label| format!("{label}: "))
						.unwrap_or_default(),
					change.action,
					change.address
				);
				Self::protect(
					&mut assessed,
					&held,
					label.as_deref(),
					&change,
					project.stack(),
					&declared,
				);
			}
		}
		assessed.xok()
	}

	/// Counts `change` against each of the `held` credentials that protects
	/// it, its own provider's whatever `stack` still declares there: the state
	/// may hold the last resource of a provider the declarations have left.
	fn protect(
		assessed: &mut [Assessed],
		held: &[usize],
		label: Option<&str>,
		change: &tofu::PlannedChange,
		stack: &ResolvedStack,
		declared: &[&str],
	) {
		for index in held {
			let one = &mut assessed[*index];
			if !one.credential.guards(&change.resource_type) {
				continue;
			}
			if let Some(reason) =
				one.credential.protects(change, stack, declared)
			{
				one.protected.push(match label {
					Some(label) => format!("{label}: {reason}"),
					None => reason,
				});
			}
		}
	}

	/// The writes the gated verb would make, planned against the stack's
	/// state alone with the vars that verb runs with.
	async fn planned_changes(
		self,
		project: &terra::Project,
		input: &Request,
	) -> Result<Vec<tofu::PlannedChange>> {
		match self {
			Self::Deploy => {
				project
					.planned_changes(&project.ambient_vars(input.parts())?, &[])
					.await
			}
			Self::Destroy => project.planned_destroy().await,
		}
	}

	/// A stack whose plan failed, settled. A held credential already stale
	/// may lack what planning reads, ie the state under a grant it is yet to
	/// hold, and a needed credential sealed nowhere yet holds nothing to read
	/// it with; either staleness decides the deploy whatever the plan says.
	/// What the deploy changes is unknown then, so every credential `guarding`
	/// the stack counts it as protected, and an elevated run hands the deploy
	/// each one's elevated credential rather than the sealed one. With every
	/// needed credential current, the failure is the error.
	fn unplanned(
		assessed: &mut [Assessed],
		guarding: &[usize],
		label: Option<&str>,
		err: BevyError,
	) -> Result {
		// every needed stale one, since which of them the plan lacked is
		// not something the failure says
		let stale = assessed
			.iter()
			.filter(|one| one.status.needed && !one.status.stale.is_empty())
			.map(|one| format!("`{}`", one.credential.id()))
			.collect::<Vec<_>>();
		if stale.is_empty() {
			return Err(err);
		}
		debug!("the plan failed while a credential is stale: {err}");
		let reason = format!(
			"{}could not plan while the {} credential{} stale, so whether \
			this deploy makes a protected change is unknown",
			label.map(|label| format!("{label}: ")).unwrap_or_default(),
			stale.join(" and "),
			match stale.len() {
				1 => " is",
				_ => "s are",
			}
		);
		for index in guarding {
			assessed[*index].protected.push(reason.clone());
		}
		Ok(())
	}

	/// The refusal of a plain deploy that cannot proceed: every reason, the
	/// human factors an elevated deploy will ask for, and the command.
	fn refusal(relay: &str, assessed: &[Assessed]) -> BevyError {
		let blocking = assessed
			.iter()
			.filter(|one| one.blocks())
			.collect::<Vec<_>>();
		bevyhow!(
			"this deploy needs `--elevated`, and nothing is written yet:\n{}\n\n\
			Run it elevated in a terminal, which asks for {}, brings the \
			credentials in line with the declarations, runs this deploy and \
			deletes any temporary credential:\n\n\t{}",
			blocking
				.iter()
				.flat_map(|one| one.reasons())
				.map(|reason| format!("- {reason}"))
				.collect::<Vec<_>>()
				.join("\n"),
			blocking
				.iter()
				.map(|one| one.credential.human_factor())
				.collect::<Vec<_>>()
				.join(" and "),
			relay
		)
	}

	/// The dry run: the stacks a matrix verb runs, where each credential
	/// stands, what it would become, and whether this deploy needs
	/// `--elevated`.
	async fn dry_run(
		caller: &AsyncEntity,
		relay: &str,
		stacks: &[(Option<SmolStr>, AsyncEntity)],
		assessed: &[Assessed],
	) -> Result<String> {
		let mut out = String::new();
		let labels = stacks
			.iter()
			.filter_map(|(label, _)| label.as_ref())
			.map(|label| format!("`{label}`"))
			.collect::<Vec<_>>();
		if !labels.is_empty() {
			out.push_str(&format!(
				"runs {}, in that order\n\n",
				labels.join(", ")
			));
		}
		for one in assessed {
			out.push_str(&format!("{}: {}\n", one.credential.id(), match (
				one.status.needed,
				one.blocks(),
				one.status.due.is_empty()
			) {
				(false, _, _) => "not needed by this launch",
				(true, false, true) => "current",
				(true, false, false) =>
					"current, and `--elevated` converges what is due",
				(true, true, _) => "needs `--elevated`",
			}));
			for line in one.reasons().chain(one.remarks()) {
				out.push_str(&format!("- {line}\n"));
			}
			if one.status.needed {
				out.push_str(&format!(
					"\n{}\n",
					one.credential.describe(caller).await?
				));
			}
		}
		if assessed.iter().any(Assessed::blocks) {
			out.push_str(&format!(
				"this deploy needs `--elevated`:\n\n\t{relay}\n"
			));
		}
		out.xok()
	}

	/// Elevate every credential that needs it (or every needed one on
	/// `roll`), then run this deploy as this launch in a child holding what
	/// each elevation produced, and undo the temporary credentials however
	/// the run ends: the child failing, or a later credential's elevation
	/// failing before the child starts.
	async fn run_elevated(
		cx: ActionContext<Request>,
		declared: &ParamsPattern,
		relay: String,
		assessed: Vec<Assessed>,
		roll: bool,
	) -> Result<Response> {
		let elevating = assessed
			.iter()
			.filter(|one| one.elevates(roll))
			.collect::<Vec<_>>();
		if elevating.is_empty() {
			info!(
				"nothing this deploy declares needs elevation, so it runs as it \
				would plainly"
			);
			return GatePass::run(cx).await;
		}
		let mut report = Vec::new();
		let mut cleanups = Vec::new();
		let mut child = ElevatedChild {
			args: Self::request_args(&cx.input, declared),
			stripped: Vec::new(),
			env: Vec::new(),
		};
		// elevate in turn, keeping every cleanup produced so far
		let mut failed = None;
		for one in elevating {
			let elevation = match one
				.credential
				.elevate(&cx.caller, ElevationAsk {
					roll,
					run: !one.protected.is_empty(),
					relay: relay.clone(),
				})
				.await
			{
				Ok(elevation) => elevation,
				Err(err) => {
					failed = Some(err);
					break;
				}
			};
			report.extend(
				elevation
					.report
					.into_iter()
					.map(|line| format!("{}: {line}", one.credential.id())),
			);
			child.env.extend(elevation.env);
			cleanups.extend(elevation.cleanup);
			child.stripped.extend(one.credential.records());
		}
		// run the child only when every elevation held
		let ran = match failed {
			Some(err) => Err(err),
			None => {
				cx.caller
					.world()
					.with(|world| {
						world
							.get_resource::<ElevatedChildRunner>()
							.cloned()
							.unwrap_or_default()
					})
					.await
					.run(child)
					.await
			}
		};
		// undo every temporary credential, however the run ended
		for cleanup in cleanups {
			match cleanup.await {
				Ok(line) => report.push(line),
				Err(err) => report.push(format!("cleanup failed: {err}")),
			}
		}
		let report = report.join("\n");
		match ran {
			Ok(()) => Response::ok_text(format!("{report}\n")).xok(),
			Err(err) => bevybail!("{err}\n{report}"),
		}
	}

	/// This request as argv, less this gate's own params, every launch knob
	/// (`--server`, `--port`, ..), which [`ChildProcess::this_launch`] and the
	/// relay carry from the launch itself, each in either spelling, and every
	/// param the route does not take, so a typo is never repeated back: the
	/// route as one `a/b` path, the way a person types it, then each param in
	/// the order written, a short key as written.
	fn request_args(input: &Request, declared: &ParamsPattern) -> Vec<String> {
		let mut args = input.parts().to_cli_args();
		args.params = declared.recognised(&args.params);
		args.params.retain(|entry| {
			let root = entry.key.split('.').next().unwrap_or_default();
			!(Self::OWN_PARAMS
				.iter()
				.any(|name| field_name_ext::same_key(name, root))
				|| BootstrapConfig::is_knob(root))
		});
		let route = args.path.join("/");
		args.path.clear();
		Some(route)
			.filter(|route| !route.is_empty())
			.into_iter()
			.chain(args.into_args())
			.collect()
	}

	/// What a person types to run this binary again: the `cargo run` that
	/// builds it, when cargo did ([`CrateRegistration::cargo_run`]), since any
	/// later build may have replaced the file at the program's path with one
	/// of other features, else the program itself.
	async fn program(world: &AsyncWorld) -> Vec<SmolStr> {
		let program = env_ext::program();
		let cargo_run = match program
			.as_ref()
			.and_then(|program| AbsPath::new(program.as_str()).ok())
		{
			Some(program) => {
				world
					.with_state::<Query<&CrateRegistration>, _>(
						move |registrations| {
							registrations
								.iter()
								.find(|one| one.skip_prefix())
								.and_then(|one| {
									one.cargo_run(
										&AbsPath::workspace_root(),
										&program,
									)
								})
						},
					)
					.await
			}
			None => None,
		};
		cargo_run.unwrap_or_else(|| program.into_iter().collect())
	}

	/// The command a person runs in a terminal to deploy this elevated:
	/// `program`, this launch's knobs and the request's recognised params, its
	/// gate params replaced by `--elevated`. Composed from what was parsed
	/// rather than the raw argv, which may hold the very typo that led here.
	/// The stage is always named, though `launch` renders none at its
	/// default, since a launch reads a stage it is not given from
	/// `BEET_STAGE`: the relay deploys the stage this launch assessed in any
	/// shell, never prod for dev.
	fn relay(
		program: Vec<SmolStr>,
		launch: &BootstrapConfig,
		input: &Request,
		declared: &ParamsPattern,
	) -> String {
		program
			.into_iter()
			.chain(launch.to_argv().unwrap_or_default())
			.chain(
				(launch.stage == StageName::default()).then(|| {
					SmolStr::from(format!("--stage={}", launch.stage))
				}),
			)
			.chain(
				Self::request_args(input, declared)
					.into_iter()
					.map(SmolStr::from),
			)
			.chain([SmolStr::from("--elevated")])
			.map(|arg| Self::quote(&arg))
			.collect::<Vec<_>>()
			.join(" ")
	}

	/// `arg` as a shell reads it back: bare when plain, else single quoted.
	fn quote(arg: &str) -> String {
		let plain = !arg.is_empty()
			&& arg.chars().all(|char| {
				char.is_ascii_alphanumeric() || "-_=./:,@%+".contains(char)
			});
		match plain {
			true => arg.to_string(),
			false => format!("'{}'", arg.replace('\'', r"'\''")),
		}
	}
}

/// The child an elevated deploy runs in: the request re-run as this launch,
/// less the gate's own params.
pub(crate) struct ElevatedChild {
	/// The route and its params, see [`DeployGate::request_args`].
	args: Vec<String>,
	/// The records removed from the child's environment, so its launch loads
	/// the values the elevation just sealed rather than inheriting the ones
	/// this launch loaded before them.
	stripped: Vec<&'static str>,
	/// What the child runs as, set after `stripped` is removed.
	env: Vec<(SmolStr, SmolStr)>,
}

impl ElevatedChild {
	/// Spawn this launch with the child's args and environment, failing when
	/// it exits unsuccessfully.
	async fn spawn(self) -> Result {
		let process = self.env.iter().fold(
			self.stripped.iter().fold(
				ChildProcess::this_launch(&self.args)?,
				|process, record| process.without_env(*record),
			),
			|process, (key, value)| {
				process
					.with_secret(value.clone())
					.with_env(key.clone(), value.clone())
			},
		);
		let status = process.spawn()?.status().await?;
		match status.success() {
			true => OK,
			false => bevybail!(
				"`{}` exited with {}",
				self.args.join(" "),
				status.code().unwrap_or(-1)
			),
		}
	}
}

/// What runs an elevated deploy's [`ElevatedChild`]: a spawned process
/// ([`ElevatedChild::spawn`]) unless the world holds another, which is how a
/// test stands in for the child without spawning one.
#[derive(Clone, Resource)]
pub(crate) struct ElevatedChildRunner(
	Arc<
		dyn 'static
			+ Send
			+ Sync
			+ Fn(ElevatedChild) -> SendBoxedFuture<Result>,
	>,
);

impl Default for ElevatedChildRunner {
	fn default() -> Self { Self(Arc::new(|child| Box::pin(child.spawn()))) }
}

impl ElevatedChildRunner {
	/// Run `child` to its exit.
	async fn run(&self, child: ElevatedChild) -> Result {
		(self.0)(child).await
	}
}

/// Observer: put a [`DeployGate`] in front of a [`RouteMatrix`] verb whose
/// every target is gated, once its targets resolve, so a package's verb passes
/// one gate for every stack it lists; a verb mixing gated and ungated targets
/// fails the load naming both.
pub(crate) fn gate_matrix(
	ev: On<RouteMatrixResolved>,
	steps: Query<&RouteMatrixStep>,
	gated: Query<&DeployGate>,
	mut commands: Commands,
) {
	let Ok(step) = steps.get(ev.entity) else {
		return;
	};
	let (gates, open): (Vec<_>, Vec<_>) = step
		.targets
		.iter()
		.partition(|target| gated.contains(target.entity));
	if gates.is_empty() {
		return;
	}
	if open.is_empty() {
		// a verb tearing its stacks down plans their destroys
		let gate = gates
			.iter()
			.filter_map(|target| gated.get(target.entity).ok())
			.find(|gate| **gate == DeployGate::Destroy)
			.copied()
			.unwrap_or_default();
		commands
			.entity(ev.entity)
			.insert(gate.guard(Action::new_async(DeployGate::run_matrix)));
		return;
	}
	let names = |targets: &[&RouteMatrixTarget]| {
		targets
			.iter()
			.map(|target| format!("`{}`", target.path.join("/")))
			.collect::<Vec<_>>()
			.join(", ")
	};
	let err = bevyhow!(
		"the matrix verb `{}` lists {}, gated by the deploy credentials, \
		beside {}, which {} not: half a gate is none, so list them under \
		separate verbs",
		step.verb,
		names(&gates),
		names(&open),
		match open.len() {
			1 => "is",
			_ => "are",
		}
	);
	error!("{err}");
	commands
		.entity(ev.root)
		.insert(TemplateError::new(CloneError::new(err)));
}

#[cfg(test)]
mod test {
	use super::ElevationParams;
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;
	use std::sync::Arc;

	/// A credential answering with fixed reasons that counts how often it is
	/// asked, guarding nothing so no stack is planned, and held as `holding`.
	#[derive(Clone)]
	struct Counted {
		id: &'static str,
		stale: Vec<String>,
		due: Vec<String>,
		asked: Store<usize>,
		holding: Holding,
		/// Where elevating logs `elevated <id>` and its cleanup `cleaned <id>`,
		/// or `None` for an elevation that fails.
		elevates: Option<Store<Vec<String>>>,
	}

	impl Counted {
		/// Held sealed, so its reasons block.
		fn sealed(stale: &[&str], asked: Store<usize>) -> Self {
			Self {
				id: "counted",
				stale: stale.iter().map(ToString::to_string).collect(),
				due: Vec::new(),
				asked,
				holding: Holding::Sealed,
				elevates: None,
			}
		}
	}

	impl DeployCredentialProvider for Counted {
		fn id(&self) -> &'static str { self.id }

		fn human_factor(&self) -> &'static str { "a counted code" }

		fn records(&self) -> &'static [&'static str] { &["COUNTED"] }

		fn guards(&self, _declared: &str) -> bool { false }

		fn protects(
			&self,
			_change: &tofu::PlannedChange,
			_stack: &ResolvedStack,
			_declared: &[&str],
		) -> Option<String> {
			None
		}

		fn status(
			&self,
			_caller: AsyncEntity,
		) -> SendBoxedFuture<Result<CredentialStatus>> {
			self.asked.set(self.asked.get() + 1);
			let stale = self.stale.clone();
			let due = self.due.clone();
			Box::pin(async move {
				CredentialStatus {
					needed: true,
					stale,
					due,
					..default()
				}
				.xok()
			})
		}

		fn elevate(
			&self,
			_caller: AsyncEntity,
			_ask: ElevationAsk,
		) -> SendBoxedFuture<Result<CredentialElevation>> {
			let id = self.id;
			let Some(log) = self.elevates else {
				return Box::pin(async move { bevybail!("{id} refused") });
			};
			log.push(format!("elevated {id}"));
			Box::pin(async move {
				CredentialElevation {
					report: vec!["converged".into()],
					env: vec![(id.to_uppercase().into(), "temporary".into())],
					cleanup: Some(Box::pin(async move {
						log.push(format!("cleaned {id}"));
						format!("{id} deleted").xok()
					})),
				}
				.xok()
			})
		}

		fn describe(
			&self,
			_caller: AsyncEntity,
		) -> SendBoxedFuture<Result<String>> {
			Box::pin(async { "counted: as declared\n".to_string().xok() })
		}

		fn holding(
			&self,
			_caller: AsyncEntity,
		) -> SendBoxedFuture<Result<Holding>> {
			let holding = self.holding;
			Box::pin(async move { holding.xok() })
		}
	}

	/// A package as an entry declares one: the stacks `site` and `mail`, each
	/// with a lifecycle and its state kept locally, a plain `other/deploy`,
	/// and `all` over `matrix`, settled as a load settles it, `credentials`
	/// its declared ones.
	fn package(
		credentials: impl IntoIterator<Item = Counted>,
		matrix: RouteMatrix,
	) -> (World, Entity, TempDir) {
		let mut world = (AsyncPlugin, RouterPlugin, InfraPlugin).into_world();
		let (deployment, dir) = Deployment::default_local();
		world.insert_resource(deployment);
		world.init_resource::<RuntimeConfig>();
		for credential in credentials {
			world.spawn(DeployCredential::new(credential));
		}
		let stack = |name: &str| {
			(
				PathPartial::new(name),
				Stack::new(StackName::parse(name).unwrap()),
				AwsRegion::new("us-west-2"),
			)
		};
		let root = world
			.spawn((Router::with_defaults(), children![
				stack("site"),
				stack("mail"),
				(PathPartial::new("other"), children![(
					PathPartial::new("deploy"),
					Action::<Request, Response>::new_async(
						async |_: ActionContext<Request>| Response::ok().xok()
					),
				)]),
				(PathPartial::new("all"), matrix),
			]))
			.flush();
		let stacks = world
			.query_filtered::<Entity, With<Stack>>()
			.iter(&world)
			.collect::<Vec<_>>();
		for stack in stacks {
			let deploy = world.spawn(Group).flush();
			let destroy = world.spawn(Group).flush();
			world
				.entity_mut(stack)
				.insert_template(DeployRoutes {
					deploy: Some(deploy),
					destroy: Some(destroy),
				})
				.unwrap();
		}
		world.flush();
		world
			.entity_mut(root)
			.trigger_target(|entity| Ready { entity });
		world.flush();
		(world, root, dir)
	}

	/// A matrix verb whose every target is gated is gated too, taking the
	/// gate's params; one whose targets are ungated stays as it was.
	#[beet_core::test]
	fn gates_a_verb_whose_targets_are_all_gated() {
		let (world, root, _dir) = package(
			None,
			RouteMatrix::new(["site", "mail"], ["plan", "deploy"]),
		);
		world.entity(root).get::<TemplateError>().xpect_none();
		let tree = RouteTree::of(&world, root).unwrap();
		let deploy = tree.find(&["all", "deploy"]).unwrap();
		world
			.entity(deploy.entity)
			.contains::<DeployGate>()
			.xpect_true();
		deploy.params.declares_flag("elevated").xpect_true();
		world
			.entity(tree.find(&["all", "plan"]).unwrap().entity)
			.contains::<DeployGate>()
			.xpect_false();
	}

	/// A teardown is planned as one: `destroy` carries a
	/// [`DeployGate::Destroy`], and a matrix verb over teardowns inherits it,
	/// where `deploy` plans forward.
	#[beet_core::test]
	fn a_teardown_plans_its_destroy() {
		let (world, root, _dir) = package(
			None,
			RouteMatrix::new(["site", "mail"], ["deploy", "destroy"]),
		);
		let tree = RouteTree::of(&world, root).unwrap();
		let gate = |path: &[&str]| {
			*world
				.entity(tree.find(path).unwrap().entity)
				.get::<DeployGate>()
				.unwrap()
		};
		gate(&["site", "destroy"]).xpect_eq(DeployGate::Destroy);
		gate(&["site", "deploy"]).xpect_eq(DeployGate::Deploy);
		gate(&["all", "destroy"]).xpect_eq(DeployGate::Destroy);
		gate(&["all", "deploy"]).xpect_eq(DeployGate::Deploy);
	}

	/// Half a gate is none: a verb listing a gated target beside an ungated
	/// one fails the load naming both.
	#[beet_core::test]
	fn a_mixed_verb_fails_the_load() {
		let (world, root, _dir) =
			package(None, RouteMatrix::new(["site", "other"], ["deploy"]));
		world
			.entity(root)
			.get::<TemplateError>()
			.unwrap()
			.error
			.to_string()
			.xpect_contains("`site/deploy`")
			.xpect_contains("`other/deploy`");
	}

	/// A package's deploy asks each credential once however many stacks it
	/// lists, then runs each stack past its own gate rather than through it;
	/// a stack's own deploy still asks for itself.
	#[beet_core::test]
	async fn assesses_a_package_once() {
		let asked = Store::new(0);
		let (mut world, root, _dir) = package(
			Some(Counted::sealed(&[], asked)),
			RouteMatrix::new(["site", "mail"], ["deploy"]),
		);
		world
			.entity_mut(root)
			.exchange(Request::get("all/deploy"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		asked.get().xpect_eq(1);
		world
			.entity_mut(root)
			.exchange(Request::get("site/deploy"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		asked.get().xpect_eq(2);
	}

	/// A package's deploy that cannot proceed refuses once, naming every
	/// reason and the one package command to run elevated.
	#[beet_core::test]
	async fn refuses_a_package_once() {
		let asked = Store::new(0);
		let (mut world, root, _dir) = package(
			Some(Counted::sealed(&["counted: needs `x`"], asked)),
			RouteMatrix::new(["site", "mail"], ["deploy"]),
		);
		let response = world
			.entity_mut(root)
			.exchange(Request::get("all/deploy"))
			.await;
		response.status().is_ok().xpect_false();
		response
			.text()
			.await
			.unwrap()
			.xpect_contains("- counted: needs `x`")
			.xpect_contains("all/deploy --elevated");
		asked.get().xpect_eq(1);
	}

	/// Running as another credential (an administrator's, CI's), the sealed
	/// one's shortcomings block nothing; running as none at all, they do,
	/// since there is nothing to run as.
	#[beet_core::test]
	async fn only_the_sealed_credential_is_held_to_its_grants() {
		let deploy = async |holding: Holding| {
			let (mut world, root, _dir) = package(
				Some(Counted {
					holding,
					..Counted::sealed(&["counted: needs `x`"], Store::new(0))
				}),
				RouteMatrix::new(["site"], ["deploy"]),
			);
			world
				.entity_mut(root)
				.exchange(Request::get("site/deploy"))
				.await
				.status()
		};
		deploy(Holding::Another).await.xpect_eq(StatusCode::OK);
		deploy(Holding::Sealed).await.is_ok().xpect_false();
		deploy(Holding::None).await.is_ok().xpect_false();
	}

	/// A deploy running as a credential the package seals with its grants, which
	/// the entry declares no credential for, refuses before anything runs,
	/// naming the record; running as another value of it, the provider judges.
	///
	/// REGRESSION: the `beetmania` example declared no deploy credential, so
	/// its first deploy ran ungated and met the missing grants as AWS
	/// `AccessDenied` midway through tofu.
	#[beet_core::test]
	async fn refuses_an_undeclared_sealed_credential() {
		const KEY: &str = "BEET_TEST_GATE_UNDECLARED_KEY";
		let deploy = async |value: &str| {
			let (mut world, root, _dir) =
				package(None, RouteMatrix::new(["site"], ["deploy"]));
			world.spawn(OpenSecrets {
				secrets: BTreeMap::from([(KEY.into(), Secret {
					name: KEY.into(),
					group: "default".into(),
					value: "sealed".into(),
					record: SecretRecord {
						note: Some("test deploy credential `x`: sealed".into()),
						metadata: BTreeMap::from([(
							DeployCredential::GRANTS.into(),
							"x".into(),
						)]),
						..default()
					},
				})]),
				..default()
			});
			unsafe { env_ext::set_var(KEY, value) }.unwrap();
			let response = world
				.entity_mut(root)
				.exchange(Request::get("site/deploy"))
				.await;
			unsafe { env_ext::remove_var(KEY) }.unwrap();
			response
		};
		let refused = deploy("sealed").await;
		refused.status().is_ok().xpect_false();
		refused
			.text()
			.await
			.unwrap()
			.xpect_contains(&format!("`{KEY}` (test deploy credential `x`)"))
			.xpect_contains("declares no deploy credential");
		deploy("another").await.status().xpect_eq(StatusCode::OK);
	}

	/// A launch declaring a credential whose sealed record another entry owns
	/// refuses before anything runs, naming the owner and the document, dry
	/// run and elevated run alike; a record naming this entry, or none (sealed
	/// before records named one), deploys.
	///
	/// REGRESSION: the package's one secrets document held a credential every
	/// entry converged to its own needs, so the example's key could redeploy
	/// the site's lambda.
	#[beet_core::test]
	async fn refuses_a_credential_another_entry_owns() {
		let deploy = async |owner: Option<&str>, args: &str| {
			let (mut world, root, _dir) = package(
				[Counted::sealed(&[], Store::default())],
				RouteMatrix::new(["site"], ["deploy"]),
			);
			world.insert_resource(RuntimeConfig {
				package: package_name!("beetmania"),
				..default()
			});
			world.spawn(OpenSecrets {
				secrets: BTreeMap::from([("COUNTED".into(), Secret {
					name: "COUNTED".into(),
					group: "default".into(),
					value: "sealed".into(),
					record: SecretRecord {
						metadata: owner
							.map(|owner| {
								(
									SmolStr::from(DeployCredential::ENTRY),
									SmolStr::from(owner),
								)
							})
							.into_iter()
							.collect(),
						..default()
					},
				})]),
				..default()
			});
			world
				.entity_mut(root)
				.exchange(Request::from_cli_str(args))
				.await
		};
		for args in [
			"site/deploy",
			"site/deploy --dry-run",
			"site/deploy --elevated",
		] {
			let refused = deploy(Some("beet-site"), args).await;
			refused.status().is_ok().xpect_false();
			refused
				.text()
				.await
				.unwrap()
				.xpect_contains("`beetmania`")
				.xpect_contains("belongs to the `beet-site` entry")
				.xpect_contains("secrets document");
		}
		deploy(Some("beetmania"), "site/deploy")
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		deploy(None, "site/deploy")
			.await
			.status()
			.xpect_eq(StatusCode::OK);
	}

	/// Deploy `site/deploy --elevated` with `credentials`, each blocking, and
	/// the child standing in for the process answering `child`: the
	/// response, then what the run logged in order, the child's args and
	/// environment included.
	async fn deploy_elevated(
		credentials: impl IntoIterator<Item = Counted>,
		log: Store<Vec<String>>,
		child: fn() -> Result,
	) -> (Response, Vec<String>) {
		let (mut world, root, _dir) =
			package(credentials, RouteMatrix::new(["site"], ["deploy"]));
		world.insert_resource(super::ElevatedChildRunner(Arc::new(
			move |ran: super::ElevatedChild| {
				log.push(format!(
					"child {} without {} with {}",
					ran.args.join(" "),
					ran.stripped.join(","),
					ran.env
						.iter()
						.map(|(key, value)| format!("{key}={value}"))
						.collect::<Vec<_>>()
						.join(",")
				));
				Box::pin(async move { child() })
			},
		)));
		let response = world
			.entity_mut(root)
			.exchange(Request::from_cli_str("site/deploy --elevated"))
			.await;
		(response, log.get())
	}

	/// A credential that elevates into `log`, blocking on a stale grant.
	fn elevating(id: &'static str, log: Store<Vec<String>>) -> Counted {
		Counted {
			id,
			elevates: Some(log),
			..Counted::sealed(&["needs `x`"], Store::new(0))
		}
	}

	/// An elevated run deletes its temporary credentials however the run
	/// ends: after a child that succeeds, after one that fails, and when a
	/// later credential's elevation fails, which then never starts the child.
	#[beet_core::test]
	async fn cleans_up_however_an_elevated_run_ends() {
		let log = Store::new_vec();
		let (response, logged) =
			deploy_elevated([elevating("first", log)], log, || OK).await;
		response.status().xpect_eq(StatusCode::OK);
		logged.xpect_eq(vec![
			"elevated first".to_string(),
			"child site/deploy without COUNTED with FIRST=temporary".into(),
			"cleaned first".into(),
		]);

		let log = Store::new_vec();
		let (response, logged) =
			deploy_elevated([elevating("first", log)], log, || {
				bevybail!("the child exited with 1")
			})
			.await;
		response.status().is_ok().xpect_false();
		response
			.text()
			.await
			.unwrap()
			.xpect_contains("the child exited with 1")
			.xpect_contains("first deleted");
		logged.last().unwrap().xpect_eq("cleaned first");

		let log = Store::new_vec();
		let (response, logged) = deploy_elevated(
			[elevating("first", log), Counted {
				id: "second",
				..Counted::sealed(&["needs `y`"], Store::new(0))
			}],
			log,
			|| OK,
		)
		.await;
		response
			.text()
			.await
			.unwrap()
			.xpect_contains("second refused")
			.xpect_contains("first deleted");
		logged.xpect_eq(vec![
			"elevated first".to_string(),
			"cleaned first".into(),
		]);
	}

	/// A credential with something due and nothing stale blocks no plain
	/// deploy, says so in a dry run, and an elevated one converges it.
	///
	/// REGRESSION: the root entry's credential still held the grants of the
	/// entries that took their own, each logged as dropped by "the next
	/// elevated deploy", and `deploy --elevated` ran plainly, dropping none.
	#[beet_core::test]
	async fn elevates_what_is_due() {
		let due = |log: Store<Vec<String>>| {
			Counted {
				due: vec![
					"counted: holds `x`, which nothing declares now".into(),
				],
				..elevating("due", log)
			}
			.xmap(|counted| Counted {
				stale: Vec::new(),
				..counted
			})
		};
		let log = Store::new_vec();
		let (mut world, root, _dir) =
			package([due(log)], RouteMatrix::new(["site"], ["deploy"]));
		world
			.entity_mut(root)
			.exchange_str(Request::from_cli_str("site/deploy --dry-run"))
			.await
			.xpect_contains("due: current, and `--elevated` converges")
			.xpect_contains("- counted: holds `x`");
		world
			.entity_mut(root)
			.exchange(Request::from_cli_str("site/deploy"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		log.get().xpect_empty();

		let log = Store::new_vec();
		let (response, logged) = deploy_elevated([due(log)], log, || OK).await;
		response.status().xpect_eq(StatusCode::OK);
		logged.first().unwrap().xpect_eq("elevated due");
	}

	/// A package's dry run names every stack it lists, in order, and answers
	/// for each credential without running any of them.
	#[beet_core::test]
	async fn dry_runs_every_listed_stack() {
		let asked = Store::new(0);
		let (mut world, root, _dir) = package(
			Some(Counted::sealed(&[], asked)),
			RouteMatrix::new(["site", "mail"], ["deploy"]),
		);
		world
			.entity_mut(root)
			.exchange_str(Request::from_cli_str("all/deploy --dry-run"))
			.await
			.xpect_contains("runs `site`, `mail`, in that order")
			.xpect_contains("counted: current")
			.xpect_contains("counted: as declared");
		asked.get().xpect_eq(1);
	}

	/// A param a gated route might take beside the gate's own.
	#[derive(Reflect)]
	#[allow(dead_code)]
	struct NoteParams {
		note: Option<String>,
	}

	/// What a gated route with a `--note` param takes.
	fn declared() -> ParamsPattern {
		ParamsPattern::from_declarations([(
			Entity::PLACEHOLDER,
			ParamsScope::Route,
			&ParamsDeclaration::new::<
				super::DeployGate,
				(ElevationParams, NoteParams),
			>(),
		)])
		.unwrap()
	}

	/// One credential's answer, blocking for each `stale` or `protected`.
	fn assessed(stale: &[&str], protected: &[&str]) -> super::Assessed {
		super::Assessed {
			credential: DeployCredential::new(
				CloudflareDeployCredential::default(),
			),
			status: CredentialStatus {
				needed: true,
				stale: stale.iter().map(ToString::to_string).collect(),
				..default()
			},
			protected: protected.iter().map(ToString::to_string).collect(),
		}
	}

	/// A stack that left a provider still answers to its credential for what
	/// the state holds there, and to no other's.
	///
	/// REGRESSION: a stack moved from a function to a Worker declared nothing
	/// at AWS, so no planned removal was judged: the function's was called
	/// current, for a key that could not make it, and `--elevated` had nothing
	/// to elevate.
	#[beet_core::test]
	fn protects_what_a_departed_provider_left() {
		let mut held = vec![super::Assessed {
			credential: DeployCredential::new(AwsDeployCredential),
			..assessed(&[], &[])
		}];
		held.push(assessed(&[], &[]));
		super::DeployGate::protect(
			&mut held,
			&[0, 1],
			None,
			&tofu::PlannedChange {
				address: "aws_lambda_function.x".into(),
				resource_type: "aws_lambda_function".into(),
				action: "delete".into(),
			},
			&Stack::new(stack_name!("app")).resolve(&default()),
			&["cloudflare_r2_bucket"],
		);
		held[0].blocks().xpect_true();
		held[0].protected[0]
			.as_str()
			.xpect_contains("service `lambda`");
		held[1].blocks().xpect_false();
	}

	/// A refusal names every reason of every credential that blocks, the human
	/// factor each will ask for, and the command to run elevated; a credential
	/// that does not block is not mentioned.
	#[beet_core::test]
	fn refuses_naming_every_reason() {
		super::DeployGate::refusal(
			&super::DeployGate::relay(
				vec!["beet".into()],
				&default(),
				&Request::from_cli_str("mail/deploy"),
				&declared(),
			),
			&[
				assessed(&["cloudflare: needs `Zone > DNS Write on a.b`"], &[]),
				assessed(&[], &["this deploy would update `x.lock`"]),
				assessed(&[], &[]),
			],
		)
		.to_string()
		.xpect_contains("nothing is written yet")
		.xpect_contains("- cloudflare: needs `Zone > DNS Write on a.b`")
		.xpect_contains("- this deploy would update `x.lock`")
		.xpect_contains("the Cloudflare dashboard login")
		.xpect_contains("mail/deploy --elevated");
	}

	/// A plan failing while a held credential is stale counts as protected
	/// for every credential guarding the stack, since what it changes is
	/// unknown: a key moved into a new account holds no grant on another
	/// stack name's state, so its plan cannot take the lock. So does one whose
	/// needed credential is sealed nowhere yet, held or not: an entry's fresh
	/// document holding a carried over token but no AWS pair cannot reach its
	/// state backend at all. One failing while every needed credential is
	/// current is the error.
	///
	/// REGRESSION: `site/` moved to a document of its own, holding its
	/// Cloudflare token before its first AWS pair, and its dry run failed
	/// resolving the stack's state backend as the machine's ambient AWS
	/// identity rather than saying it needs `--elevated`.
	#[beet_core::test]
	fn an_unplanned_stack_runs_elevated() {
		let mut held = vec![
			assessed(&[], &[]),
			assessed(&["needs x"], &[]),
			assessed(&[], &[]),
		];
		super::DeployGate::unplanned(
			&mut held,
			&[0, 1],
			Some("shared"),
			bevyhow!("lock denied"),
		)
		.unwrap();
		held[0].protected[0]
			.clone()
			.xpect_contains("shared: could not plan while the");
		held[1].protected.len().xpect_eq(1);
		held[2].blocks().xpect_false();
		// the stale one is needed but not held: still settled
		let mut fresh = vec![assessed(&[], &[]), assessed(&["no key"], &[])];
		super::DeployGate::unplanned(
			&mut fresh,
			&[0],
			None,
			bevyhow!("no backend"),
		)
		.unwrap();
		fresh[0].protected.len().xpect_eq(1);
		super::DeployGate::unplanned(
			&mut [assessed(&[], &[])],
			&[0],
			None,
			bevyhow!("lock denied"),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("lock denied");
	}

	/// A relayed command is this request less the gate's own params, in
	/// either spelling, with `--elevated` appended, and a value with spaces
	/// quoted, each param in the order written so the suggestion is the same
	/// every time.
	#[beet_core::test]
	fn relays_the_deploy_elevated() {
		let request = Request::from_cli_str(
			"mail/deploy --dry-run --dry_run --roll --note='a b'",
		);
		let args = super::DeployGate::request_args(&request, &declared());
		args.iter().any(|arg| arg == "mail/deploy").xpect_true();
		args.iter()
			.any(|arg| arg.starts_with("--dry") || arg == "--roll")
			.xpect_false();
		super::DeployGate::relay(
			vec!["beet".into()],
			&default(),
			&request,
			&declared(),
		)
		.xpect_starts_with("beet ")
		.xpect_contains("mail/deploy")
		.xpect_contains("'--note=a b'")
		.xpect_ends_with("--elevated");
	}

	/// A relayed command names its stage, the default included, so a shell
	/// whose `BEET_STAGE` says otherwise deploys the stage assessed.
	///
	/// REGRESSION: a dev deploy's relay named no stage, which run where
	/// `BEET_STAGE=prod` would have deployed prod elevated.
	#[beet_core::test]
	fn relays_the_stage_assessed() {
		let request = Request::from_cli_str("site/deploy");
		let relay = |stage: &str| {
			let mut launch = BootstrapConfig::default();
			launch.stage = StageName::parse(stage).unwrap();
			super::DeployGate::relay(
				vec!["beet".into()],
				&launch,
				&request,
				&declared(),
			)
		};
		relay("dev").xpect_contains(" --stage=dev ");
		relay("prod").matches("--stage=").count().xpect_eq(1);
	}

	/// REGRESSION: the gate assessed a `destroy` on the apply's plan, which
	/// for a standing stack holds no deletion, so a teardown no stored
	/// credential may make (a prod bucket's) passed the gate to fail halfway
	/// through the destroy. Each gate plans its own verb's change set.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn assesses_the_verb_it_gates() {
		terra::tofu::test_support::require().await.unwrap();
		StateEncryption::ensure_test_passphrase();
		let (stack, deployment, dir) = ResolvedStack::default_local();
		let mut config = deployment.create_config(&stack);
		config
			.add_untyped_resource(
				"terraform_data",
				"box",
				&value!({ "input": "box" }),
			)
			.unwrap();
		let project = terra::Project::new(
			stack,
			deployment,
			config,
			LocalBackend::new(dir.join("state")).into(),
		);
		project.apply().await.unwrap();
		let request = Request::from_cli_str("destroy");
		super::DeployGate::Deploy
			.planned_changes(&project, &request)
			.await
			.unwrap()
			.xpect_empty();
		super::DeployGate::Destroy
			.planned_changes(&project, &request)
			.await
			.unwrap()
			.into_iter()
			.map(|change| (change.address, change.action))
			.collect::<Vec<_>>()
			.xpect_eq(vec![(
				SmolStr::from("terraform_data.box"),
				SmolStr::from("delete"),
			)]);
	}

	/// REGRESSION: `deploy --elevate` (the `d` missing) ran a plain deploy whose
	/// refusal told the user to run `deploy --elevate --elevated`, echoing the
	/// typo into the command it suggested. The suggestion is composed from the
	/// params the route declares, so an unrecognised one never reaches it.
	#[beet_core::test]
	fn refusal_repeats_no_unrecognised_param() {
		let request = Request::from_cli_str("deploy --elevate --note=ship");
		super::DeployGate::request_args(&request, &declared())
			.xpect_eq(vec!["deploy".to_string(), "--note=ship".to_string()]);
		super::DeployGate::refusal(
			&super::DeployGate::relay(
				vec!["beet".into()],
				&default(),
				&request,
				&declared(),
			),
			&[assessed(&["cloudflare: stale"], &[])],
		)
		.to_string()
		.xpect_contains("deploy --note=ship --elevated")
		.xnot()
		.xpect_contains("--elevate ");
	}
}
