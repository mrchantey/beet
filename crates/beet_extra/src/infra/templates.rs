//! Markup wrappers for the infra example types that are not directly spawnable.
//!
//! Most deploy types are reflect components spawned directly by tag (eg
//! `<Stack/>`, `<S3BucketBlock/>`, `<CloudflareWorkerBlock/>`). The wrappers here
//! cover the rest: types that build a non-`Reflect` value (a [`BuildArtifact`]'s
//! `ChildProcess`, an action route bundle) or compute stack-derived config. A thin
//! `#[template]` wraps each: its props struct is reflect-registered, its body
//! builds the bundle. Beside them sits [`StateBackendToggle`], the router
//! middleware an example switching state backends per launch declares.
//!
//! None of them carries resource identity. That belongs to `<Stack>`, a component
//! registered in every native build: a stage or app name on a template prop is
//! absent exactly in the binary that did not link the template.
use crate::infra::infra_ext;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_infra::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;

/// `<BeetBinaryBuild features="aws"/>` — builds the generic `beet` binary
/// (release, zigbuild) with the given feature set as a [`BuildArtifact`], the markup
/// form of the infra examples' `build_beet_binary`. A deploy that ships a binary (a
/// container image, a Lambda zip) reads the produced artifact from its sibling.
#[template]
pub fn BeetBinaryBuild(#[prop] features: String) -> impl Bundle {
	infra_ext::beet_cargo_build(features).into_build_artifact()
}

/// `<ExampleBinaryBuild example="ssh_tui_site" features="ssh_tui,http_server,markdown"/>`
/// — builds a specific *example* binary (release, zigbuild) as a [`BuildArtifact`], the
/// example-target counterpart of [`BeetBinaryBuild`]. No `--no-default-features` (the
/// example needs the workspace example feature set).
#[template]
pub fn ExampleBinaryBuild(
	#[prop] example: String,
	#[prop] features: String,
) -> impl Bundle {
	CargoBuild::default()
		.with_target(BuildTarget::Zigbuild)
		.with_example(example)
		.with_additional_args(vec!["--features".into(), features.into()])
		.with_release(true)
		.into_build_artifact()
}

/// `<Router {StateBackendToggle}>` — router middleware selecting the tofu
/// state backend from the request: this account's S3 state bucket when it
/// carries `--s3-backend`, local otherwise.
///
/// The backend is a property of the LAUNCH, not of a stack's identity, so the
/// toggle lands on the process [`Deployment`] and nothing about it is authored
/// per stack. Being middleware, its flag reaches every route beneath it, so a
/// strict server accepts it and names it beside a misspelling.
#[action]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
pub async fn StateBackendToggle(
	/// Keep the tofu state in this account's S3 state bucket rather than
	/// under `.beet/infra`.
	#[param]
	s3_backend: bool,
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let caller = cx.caller.clone();
	let (request, next) = cx.take();
	let backend: StackBackend = match s3_backend {
		true => S3Backend::default().into(),
		false => LocalBackend::default().into(),
	};
	caller
		.world()
		.with_resource::<Deployment, _>(move |mut deployment| {
			deployment.set_backend(backend);
		})
		.await;
	next.call(request).await
}

/// An **opinionated** block for websites built with lambda.
/// `<LambdaSiteBlock features="lambda"/>` — the lambda deploy block plus
/// its build artifact, on one entity. They share an entity because
/// `TofuApply` pairs the `BuildArtifact` with the block on the same entity
/// to upload it under the block's label, the S3 key the lambda reads its code
/// from. The lambda runtime offers no argv, so the package-store args
/// (`http_bootstrap`) bake into the zip's `bootstrap` script (the env-to-args
/// boundary); the artifact is built on [`Ready`] ([`infra_ext::lambda_artifact`])
/// once the stack's `{PackageStoreBlock}` declaration has settled.
///
/// `authorities` publishes the site's public hostnames as api gateway custom
/// domains behind Cloudflare's edge (proxied, so they are cached and the origin
/// is never addressed directly). Without them the function answers only on the
/// gateway's default `execute-api` endpoint.
///
/// SAFETY / stage-aware DNS: those are PRODUCTION names, so only a production
/// stage publishes them; any other stage deploys the same function reachable
/// only at its own gateway endpoint. This is REQUIRED so a `dev` deploy never
/// takes the production apex, and it makes `--stage` meaningful.
#[template(system)]
pub fn LambdaSiteBlock(
	#[prop] features: String,
	/// Comma-separated public hostnames, the first being the certificate's
	/// primary domain, eg `beetmash.com,www.beetmash.com`, published into the
	/// stack's `{CloudflareZone{..}}` at render.
	#[prop(default)]
	authorities: String,
	/// The route the deployed entry dispatches, for an entry that is its own CLI
	/// and so names which of its verbs IS the site.
	#[prop]
	exec_route: Option<String>,
	/// The beet checkout to build the binary out of: an absolute path, or one
	/// relative to the workspace root that may climb out of it, ie
	/// `../beet`. A site package carrying no beet crates of its own names
	/// one; a site inside the beet workspace leaves it unset.
	#[prop]
	workspace_dir: Option<SmolPath>,
	stacks: StackQuery,
	entity: Entity,
) -> impl Bundle {
	// the ancestor `<Stack>`'s identity, behind the stage-aware DNS
	let is_production = stacks.resolve(entity).is_production();
	let block = str_ext::csv(&authorities).filter(|_| is_production).fold(
		LambdaBlock::default(),
		|block, authority| {
			block
				.with_dns(DnsProvider::cloudflare(authority).with_proxied(true))
		},
	);
	let mut build = infra_ext::beet_cargo_build(features);
	if let Some(exec_route) = exec_route {
		build = build.with_exec_route(exec_route);
	}
	if let Some(workspace_dir) = workspace_dir {
		build =
			build.with_workspace_dir(AbsPath::from_workspace(&workspace_dir));
	}
	(block, infra_ext::lambda_artifact(build))
}

/// `<LambdaJobBlock label="rollup" features="lambda" exec_route="jobs"/>`
/// — an INVOKE-ONLY lambda plus its build artifact, on one entity (paired by
/// `TofuApply`, see [`LambdaSiteBlock`]): the target a
/// `<ScheduledJobBlock/>` drives.
///
/// The counterpart of [`LambdaSiteBlock`] for work rather than serving, and the
/// difference is the whole point: it publishes no function url, no api gateway
/// and no hostname, so nothing but its declared invoker can reach it. A batch
/// job that scans a table and rewrites every row in it has no business behind an
/// endpoint whose authorization is `NONE`.
///
/// Otherwise it boots exactly as a served lambda does: the runtime offers no
/// argv, so the entry-store config (`http_bootstrap`) bakes into the zip's
/// `bootstrap` script and `exec_route` names the verb it launches. That verb
/// hosts the router the schedule's invoke is dispatched into, so what runs is a
/// route of the same entry document the site serves from.
#[template(system)]
pub fn LambdaJobBlock(
	/// The function's label, which the schedule's `target` names.
	#[prop]
	label: String,
	#[prop] features: String,
	/// The entry verb the function boots, whose router hosts the job routes an
	/// invoke dispatches.
	#[prop]
	exec_route: String,
	/// Seconds one run may take, the service maximum by default: a job sweeps a
	/// store rather than answering a request, and the first run over a history
	/// that predates it is the longest one it will ever do.
	#[prop(default = 900)]
	timeout_secs: i64,
) -> impl Bundle {
	(
		LambdaBlock::default()
			.with_label(label)
			.with_http(false)
			.with_timeout_secs(timeout_secs),
		infra_ext::lambda_artifact(
			infra_ext::beet_cargo_build(features).with_exec_route(exec_route),
		),
	)
}

/// `<LambdaWatch timeout="30s"/>` — tail the deployed lambda's logs. The log
/// group composes from the ancestor [`Stack`] when the tail runs, so nothing
/// here restates the app identity.
#[template]
pub fn LambdaWatch(timeout: Option<Duration>) -> impl Bundle {
	infra_ext::watch(
		WatchTarget::Lambda(LambdaBlock::default().label().clone()),
		timeout,
	)
}

/// `<LightsailSiteBlock features="aws"/>` — the lightsail deploy block plus
/// its build artifact, on one entity (paired by `TofuApply`, see
/// [`LambdaSiteBlock`]).
///
/// It bakes no package store uri, unlike every other site block here, and the
/// omission is the declaration. Everything a Lightsail block is given renders
/// into `user_data`, which terraform cannot update in place, so a per-deploy
/// value there rebuilds the box on every code-only deploy. The release pointer
/// carries the stack's `{PackageStoreBlock}` store instead
/// ([`ArtifactLedger::package`]), and the unit sources that pointer immediately
/// before `exec`, so the box resolves its binary and the document that binary
/// was built against from one file at every start.
///
/// It resolves nothing from its stack for the same reason: the only per-stack
/// value it wanted was the store name.
#[template]
pub fn LightsailSiteBlock(
	#[prop] features: String,
	/// The route the unit boots, for an entry that is its own CLI and so names
	/// which of its verbs IS the site.
	#[prop]
	exec_route: Option<String>,
) -> impl Bundle {
	let block = LightsailBlock::default().with_bootstrap(BootstrapConfig {
		server: Some(ServerFilter::new("http")),
		..default()
	});
	(
		match exec_route {
			Some(route) => block.with_exec_route(route),
			None => block,
		},
		infra_ext::beet_cargo_build(features).into_build_artifact(),
	)
}

/// `<LightsailWatch timeout="30s"/>` — tail the deployed instance's logs, the
/// same group its cloud-init agent forwards to. Resolves the [`Stack`] by
/// ancestry when the tail runs.
#[template]
pub fn LightsailWatch(timeout: Option<Duration>) -> impl Bundle {
	infra_ext::watch(
		WatchTarget::Instance(LightsailBlock::default().label().clone()),
		timeout,
	)
}

/// `<FargateSiteBlock exec_route="serve"/>` — the fargate deploy block wired to serve the site from
/// the stack's package store: the package-store config (`http_bootstrap`) lands in
/// the container `CMD` via the sibling `<BuildDockerImage/>`. Named to avoid
/// the [`FargateBlock`] it builds, on [`Ready`] through [`PackageStoreQuery`]
/// once the stack's `{PackageStoreBlock}` declaration has settled.
#[template]
pub fn FargateSiteBlock(
	/// The route the container boots, for an entry that is its own CLI and so
	/// names which of its verbs IS the site.
	#[prop(default)]
	exec_route: String,
) -> impl Bundle {
	OnSpawn::observe(
		move |ev: On<Ready>,
		      package_stores: PackageStoreQuery,
		      mut commands: Commands|
		      -> Result {
			commands.entity(ev.entity).insert(
				FargateBlock::default()
					.with_bootstrap(infra_ext::http_bootstrap(
						&package_stores,
						ev.entity,
					)?)
					.with_exec_route(exec_route.clone()),
			);
			Ok(())
		},
	)
}

/// `<FargateSshBlock/>` — a [`FargateBlock`] with ssh enabled. No site-store
/// wiring: its deploy bakes a specific example binary into the image rather than
/// serving a synced bucket. Named to avoid the [`FargateBlock`] it builds.
#[template]
pub fn FargateSshBlock() -> impl Bundle {
	FargateBlock::default().with_allow_ssh(true)
}

/// `<FargateWatch timeout="300s"/>` — tail the deployed service's logs.
/// Resolves the [`Stack`] by ancestry when the tail runs.
#[template]
pub fn FargateWatch(timeout: Option<Duration>) -> impl Bundle {
	infra_ext::watch(WatchTarget::Fargate, timeout)
}

/// `<LightsailBeetSiteBlock features="aws,ssh,geoip"/>` —
/// the beet website's Lightsail block plus its build artifact, on one entity
/// (paired by `TofuApply`, see [`LambdaSiteBlock`]): one `small_3_0` box
/// (2 GB, known monthly price, no NLB) serving http behind Caddy and the beet
/// ssh TUI on port 22, with STAGE-AWARE Cloudflare DNS at the static IP.
/// Runtime env wired so the binary reads its one package store (site and assets
/// alike). Store names derived from the stack (declared once).
///
/// The box presents one stable ssh fingerprint by reading its host key from
/// the stack's secret store at every start, never from anything it was
/// rendered with: the entry declares the key as a `<SecretBlock/>` and spreads
/// `{ReadsSecrets([$ssh_host_key])}` on this tag, which grants the box read on
/// exactly that secret.
///
/// Every http hostname is PROXIED and edge-cached (an `A` record at the static
/// IP): Cloudflare's edge caches per the origin's `CacheHeaders` and the zone
/// rules `<CloudflareZoneSetup/>` publishes. ssh lives on the DNS-only `app`
/// hostname (`ssh app.beet.org` / `ssh app.dev.beet.org`), since Cloudflare
/// does not proxy raw TCP. Caddy terminates TLS at the origin with a Let's
/// Encrypt cert covering every hostname, which the edge verifies (the zone
/// runs Full strict). The box's own sshd moves to port 2222, reachable
/// through the stack's ssh authority (`site/ssh`).
///
/// SAFETY / stage-aware DNS: `dev` publishes ONLY `dev.beet.org`; `prod`
/// publishes the production apex `beet.org` + `www.beet.org`. This is REQUIRED so a
/// `dev` deploy never touches production apex DNS, and it makes `--stage` meaningful.
#[template(system)]
pub fn LightsailBeetSiteBlock(
	#[prop] features: String,
	/// The boot route the unit dispatches: the site entry is a `CliServer`
	/// dispatcher, so the deployed process names which of its routes IS the site.
	#[prop(default = String::from("serve"))]
	exec_route: String,
	stacks: StackQuery,
	entity: Entity,
) -> Result<impl Bundle> {
	// the app identity comes from the ancestor `<Stack>`, else the app's own
	// `<PackageConfig/>`: one composition both the deploy and the runtime read.
	let stack = stacks.resolve(entity);
	let is_production = stack.is_production();
	let block = LightsailBlock::default()
		.with_bundle_id("small_3_0")
		.with_allow_ssh(true)
		.with_exec_route(exec_route)
		// one declaration for both channels: the block splits boot selection (the
		// package store, the transports) onto the unit's `ExecStart` and the service
		// config the runtime reads onto its `Environment=` lines. The analytics
		// table is NOT here: the site declares it, and the deployed process
		// resolves the same declaration.
		//
		// No package store: everything here renders into `user_data`, which terraform
		// cannot update in place, so a per-deploy value would rebuild the box on
		// every deploy. The release pointer carries it, resolved per start.
		.with_bootstrap(BootstrapConfig {
			server: Some(ServerFilter::new("http,ssh")),
			service_access: ServiceAccess::Remote,
			..default()
		});
	// prod claims the apex + www (proxied, edge-cached) plus the DNS-only `app`
	// hostname carrying ssh + future live apps; other stages get their
	// subdomain (proxied) + `app.dev` (DNS-only ssh).
	let block = if is_production {
		block
			.with_dns(DnsProvider::cloudflare("beet.org").with_proxied(true))
			.with_dns(
				DnsProvider::cloudflare("www.beet.org").with_proxied(true),
			)
			.with_dns(DnsProvider::cloudflare("app.beet.org"))
	} else {
		block
			.with_dns(
				DnsProvider::cloudflare("dev.beet.org").with_proxied(true),
			)
			.with_dns(DnsProvider::cloudflare("app.dev.beet.org"))
	};
	(
		block,
		infra_ext::beet_cargo_build(features).into_build_artifact(),
	)
		.xok()
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::infra::InfraExamplesPlugin;
	use beet_scene::prelude::*;

	fn test_world() -> World { core::mem::take(test_app().world_mut()) }

	/// The app a [`test_world`] is taken from, for a test adding its own
	/// templates first.
	fn test_app() -> App {
		App::new().with_plugins((
			AsyncPlugin,
			TemplatePlugin,
			DocumentPlugin,
			RouterPlugin,
			InfraExamplesPlugin,
		))
	}

	/// The router root every test's markup spawns under, addressed with the
	/// region the pinned names render in.
	fn router(world: &mut World) -> Entity {
		world
			.spawn((Router::with_defaults(), AwsRegion::new("us-west-2")))
			.id()
	}

	fn spawn_markup(world: &mut World, router: Entity, markup: &str) {
		let body = BsxParser::body(world, markup).unwrap();
		world.spawn(ChildOf(router)).insert_template(body).unwrap();
		world.flush();
	}

	/// The backend the launch's [`Deployment`] holds once `router` has served
	/// `args`.
	async fn backend_after(
		world: &mut World,
		router: Entity,
		args: &str,
	) -> StackBackend {
		world
			.entity_mut(router)
			.exchange(Request::from_cli_str(args))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		world.resource::<Deployment>().backend().clone()
	}

	/// The toggle reads the backend off each request, so `--s3-backend` is a
	/// declared param rather than an ambient argv read.
	#[beet_core::test]
	async fn the_toggle_selects_the_backend_per_request() {
		let mut world = test_world();
		let router = world
			.spawn((Router::with_defaults(), StateBackendToggle, children![
				route::exchange("run", Action::<(), &str>::new_pure(|_| "ran"))
			]))
			.flush();
		backend_after(&mut world, router, "run --s3-backend")
			.await
			.xmap(|backend| matches!(backend, StackBackend::S3(_)))
			.xpect_true();
		backend_after(&mut world, router, "run")
			.await
			.xmap(|backend| matches!(backend, StackBackend::Local(_)))
			.xpect_true();
	}

	/// The directory the one declared bucket attached under local service
	/// access, so one declaration runs both ways.
	fn attached_local_dir(world: &mut World) -> AbsPath {
		world
			.query_filtered::<&BlobStore, With<S3BucketBlock>>()
			.single(world)
			.unwrap()
			.base_dir()
			.unwrap()
	}

	/// The Worker example declares its package store on the Worker block itself:
	/// the deploy action beside it bakes `BEET_PACKAGE=r2://<binding>` into the
	/// wrangler `vars`, so the Worker boots from the binding wrangler bound with
	/// no binding name in Rust.
	#[beet_core::test]
	fn the_worker_example_bakes_its_package_store() {
		let source = fs_ext::read_to_string(
			WsPath::from(fwd_path!("examples/infra/cloudflare_workers.bsx"))
				.into_abs(),
		)
		.unwrap();
		let mut world = test_world();
		world.init_resource::<PackageConfig>();
		let router = router(&mut world);
		spawn_markup(&mut world, router, &source);
		let action = world
			.query_filtered::<Entity, With<CloudflareWorkerDeployAction>>()
			.single(&world)
			.unwrap();
		world
			.with_state::<PackageStoreQuery, _>(|package_stores| {
				package_stores.bootstrap(action)
			})
			.unwrap()
			.to_env()
			.xpect_eq(vec![(
				SmolStr::new("BEET_PACKAGE"),
				SmolStr::new("r2://SITE_BUCKET"),
			)]);
	}

	/// Every infra example renders its whole config offline, ie each block
	/// clears its render-time guards before the deploy makes any cloud call.
	///
	/// REGRESSION: the S3 data-loss guard refused `examples/infra/bucket.bsx`,
	/// whose in-place bucket declared neither `object_versioning` nor
	/// `accept_data_loss`, and nothing rendered the examples to notice.
	#[beet_core::test]
	fn every_infra_example_renders() {
		[
			"bucket",
			"cloudflare_containers",
			"cloudflare_workers",
			"custom_handle_domain",
			"fargate",
			"hello_workers",
			"lambda",
			"lightsail",
			"mail",
			"mail_comail",
			"mail_ses",
			"ssh_site",
		]
		.into_iter()
		.filter_map(|name| {
			let source = fs_ext::read_to_string(
				WsPath::new(format!("examples/infra/{name}.bsx"))
					.unwrap()
					.into_abs(),
			)
			.unwrap();
			let mut world = test_world();
			world.init_resource::<PackageConfig>();
			let router = router(&mut world);
			spawn_markup(&mut world, router, &source);
			RenderScope::render_all(&mut world)
				.and_then(|scopes| {
					scopes
						.into_iter()
						.map(RenderScope::finish)
						.collect::<Result<Vec<_>>>()
				})
				.err()
				.map(|err| format!("{name}: {err}"))
		})
		.collect::<Vec<_>>()
		.xpect_empty();
	}

	/// The site's ssh host key never renders: not into the box's `user_data`,
	/// not anywhere in `main.tf.json`, in any of the forms a rolled record
	/// takes. The deploying launch holds it in its environment (the
	/// `secrets.toml` record) exactly as a real deploy does, and the box reads
	/// it from the stack's secret store instead. The stack's parameter takes
	/// it as a write-only `value_wo` from an ephemeral variable with no
	/// default, so the value reaches the provider on apply alone and never a
	/// plan or the state; the variable sets a plan and an apply hand tofu are
	/// `write_only_variables_reach_an_apply_alone` in `beet_infra`.
	///
	/// REGRESSION: the key rode the box's env file inside `user_data`, so it
	/// was readable through the Lightsail api, the tofu state and every
	/// rendered config, and a dumped render put it into a transcript.
	#[beet_core::test]
	fn the_host_key_never_renders() {
		use base64::prelude::*;
		// a stand-in key in every form a record takes: the binary encoding,
		// the PEM file `ssh-keygen` writes around it, and base64 of that file
		let binary =
			b"openssh-key-v1\0beet render regression stand-in host key";
		let body = BASE64_STANDARD.encode(binary);
		let pem = format!(
			"-----BEGIN OPENSSH PRIVATE KEY-----\n{body}\n-----END OPENSSH PRIVATE KEY-----\n"
		);
		let record = BASE64_STANDARD.encode(&pem);
		// SAFETY: test-only, restored before returning
		unsafe { env_ext::set_var("BEET_SSH_HOST_KEY", &record) }.unwrap();

		let mut world = test_world();
		world.insert_resource(PackageConfig {
			app_name: "beet-site".into(),
			..default()
		});
		// the plaintext index the launch's `<Secrets/>` load inserts, which
		// versions the parameter
		let mut index = SecretsDocument::default();
		index.groups.insert("default".into(), SecretsGroup {
			recipients: Vec::new(),
			secrets: [("BEET_SSH_HOST_KEY".into(), SecretRecord {
				role: Some(SecretRole::EnvVar),
				modified: Some(Timestamp::from_millis(1_760_000_000_000)),
				..default()
			})]
			.into_iter()
			.collect(),
		});
		world.spawn(index);
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Stack {(CloudflareAccount("account"), CloudflareZone{domain:"beet.org", id:"zone"})}>
				<S3BucketBlock label="package" {PackageStoreBlock}/>
				<SecretBlock bx:ref="ssh_host_key" label="ssh-host-key" env="BEET_SSH_HOST_KEY"/>
				<LightsailBeetSiteBlock features="aws,ssh,geoip" {ReadsSecrets([$ssh_host_key])}/>
			</Stack>"#,
		);
		let mut renders = Vec::new();
		for stage in ["dev", "prod"] {
			let scopes =
				RenderScope::render_all_at(&mut world, &stage.into()).unwrap();
			for scope in scopes {
				let (stack, _deployment, config) = scope.finish().unwrap();
				renders.push((
					stack,
					config.to_json_string(),
					config.to_json(),
				));
			}
		}
		// SAFETY: as above
		unsafe { env_ext::remove_var("BEET_SSH_HOST_KEY") }.unwrap();

		renders.len().xpect_eq(2);
		for (stack, json, config) in renders {
			json.as_str()
				// the box is rendered, and reads the key from its store
				.xpect_contains("user_data")
				.xpect_contains(
					&stack.secret_path(&SecretRef::new("ssh-host-key")),
				)
				// in no form at all
				.xnot()
				.xpect_contains(&record)
				.xnot()
				.xpect_contains(&body)
				.xnot()
				.xpect_contains("OPENSSH PRIVATE KEY")
				.xnot()
				.xpect_contains("BEET_SSH_HOST_KEY=");
			// the parameter's value is a reference to the write-only input,
			// which is ephemeral, sensitive and has nothing to fall back to
			let parameter = config
				.get("resource")
				.and_then(|resource| resource.get("aws_ssm_parameter"))
				.unwrap()
				.as_map()
				.unwrap()
				.values()
				.next()
				.unwrap();
			parameter
				.get("value_wo")
				.unwrap()
				.as_str()
				.unwrap()
				.xpect_eq("${var.BEET_SSH_HOST_KEY}");
			parameter.get("value").xpect_none();
			let variable = config
				.get("variable")
				.and_then(|variable| variable.get("BEET_SSH_HOST_KEY"))
				.unwrap();
			variable
				.get("ephemeral")
				.unwrap()
				.as_bool()
				.unwrap()
				.xpect_true();
			variable
				.get("sensitive")
				.unwrap()
				.as_bool()
				.unwrap()
				.xpect_true();
			variable.get("default").xpect_none();
			// and the box boots after it
			config
				.get("resource")
				.and_then(|resource| resource.get("aws_lightsail_instance"))
				.unwrap()
				.to_json_string()
				.xpect_contains(&format!(
					"aws_ssm_parameter.{}",
					stack.resource_ident("ssh-host-key").label()
				));
		}
	}

	/// The declarations the served site reaches (its package tables, its
	/// archive, its ssh host key) are declared OUTSIDE every
	/// `bx:cfg`-excluded branch of the entry, so the lean binary still binds
	/// them.
	///
	/// REGRESSION: `site/main.bsx` carried its `bx:cfg` on the `<Stack>` itself,
	/// excluding the analytics store along with the deploy verbs. The served
	/// binary bound its analytics to a placeholder nothing built, the store
	/// never attached, and every analytics event on prod was dropped with
	/// nothing but a boot-time log line to show for it.
	#[beet_core::test]
	fn site_stores_survive_the_lean_binary() {
		let source = fs_ext::read_to_string(
			WsPath::from(fwd_path!("site/main.bsx")).into_abs(),
		)
		.unwrap();
		let nodes =
			BsxNode::parse_document(&source, &BsxParseConfig::bsx()).unwrap();
		// every declared `bx:ref` and table block, and whether a `bx:cfg`
		// ancestor guards it
		fn declared_refs(
			nodes: &[BsxNode],
			under_cfg: bool,
			out: &mut Vec<(String, bool)>,
		) {
			for node in nodes {
				let BsxNode::Element(el) = node else {
					continue;
				};
				let attr = |key: &str| {
					el.attributes.iter().find(|attr| attr.key == key).and_then(
						|attr| match &attr.value {
							AttrValue::Str(value) => Some(value.to_string()),
							_ => None,
						},
					)
				};
				let under_cfg = under_cfg || attr("bx:cfg").is_some();
				if let Some(name) = attr("bx:ref") {
					out.push((name, under_cfg));
				}
				if el.tag == "DynamoTableBlock" {
					out.push((el.tag.clone(), under_cfg));
				}
				declared_refs(&el.children, under_cfg, out);
			}
		}
		let mut refs = Vec::new();
		declared_refs(&nodes, false, &mut refs);
		// the host key too: the serving binary's ssh terminal reads it
		for name in ["DynamoTableBlock", "archive", "ssh_host_key"] {
			refs.iter()
				.find(|(declared, _)| declared == name)
				.unwrap()
				.1
				.xpect_false();
		}
	}

	/// A block declared outside every `<Stack>` resolves the process default
	/// rather than raising: it belongs to no deploy's config, but its declaration
	/// still names the resource this process would.
	///
	/// REGRESSION: `examples/infra/bucket.bsx` and `lambda.bsx` both HUNG. Their
	/// `<S3BucketBlock/>` sat in a host template's slot, so at attach time it was
	/// still parented to the unresolved element and had no ancestor `<Stack>`;
	/// resolution used to `bevybail!` there, and a raise in a queued command left
	/// the process with nothing to run and no output.
	#[beet_core::test]
	fn a_stackless_block_resolves_the_default_stack() {
		let mut world = test_world();
		world.insert_resource(PackageConfig {
			app_name: "bucket-example".into(),
			..default()
		});
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Route path="run" {ExchangeSequence}>
				<S3BucketBlock label="my-bucket" deploy_versioned=false/>
			</Route>"#,
		);
		world
			.query::<&S3BucketBlock>()
			.single(&world)
			.unwrap()
			.bucket_name(&Stack::default().resolve(&PackageConfig {
				app_name: "bucket-example".into(),
				..default()
			}))
			.xpect_eq("bucket-example--dev--my-bucket");
		attached_local_dir(&mut world).xpect_eq(
			ServiceAccess::local_store_dir("bucket-example--dev--my-bucket")
				.unwrap()
				.into_abs(),
		);
	}

	/// A block declared under an explicit `<Stack>` resolves THAT stack, through
	/// the `<Route>` it is nested in: the shape every entry now authors, where
	/// identity is a registered component on the tree rather than a prop on a
	/// template the binary may not have linked.
	#[beet_core::test]
	fn a_stack_ancestor_names_the_block() {
		let mut world = test_world();
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Stack app_name="bucket-example" stage="staging">
				<Route path="run" {ExchangeSequence}>
					<S3BucketBlock label="my-bucket" deploy_versioned=false/>
				</Route>
			</Stack>"#,
		);
		world
			.query::<&S3BucketBlock>()
			.single(&world)
			.unwrap()
			.bucket_name(
				&Stack::new("bucket-example")
					.with_stage("staging")
					.resolve(&PackageConfig::default()),
			)
			.xpect_eq("bucket-example--staging--my-bucket");
	}

	/// One declaration, two meanings. The site declares its analytics bucket
	/// once under its stage `<Stack>`; the deploy provisions that bucket and the
	/// runtime attaches a store for the same resolved name. The two strings agree
	/// for every stage.
	///
	/// A resource belongs to the stack it is authored under and to no other, so
	/// the `shared` stack (whose reason to exist is resources no stage deploy
	/// owns) never provisions it. That used to be inferred: an unscoped block was
	/// ADOPTED by whichever host matched the process stage, which is one
	/// misplaced declaration away from provisioning into the wrong stack.
	///
	/// REGRESSION: the two sides used to derive the name independently, and
	/// `site/main.bsx` declared no app name, so the runtime fell back to the
	/// kebab-cased title and wrote to `beet--<stage>--analytics`, a store the
	/// deploy never creates. Every event on the live site failed with a DynamoDB
	/// `ResourceNotFoundException` while the site served perfectly and the
	/// summary reported `0 events` on a green deploy. The backend has changed;
	/// the way two independent derivations disagree has not.
	#[beet_core::test]
	fn one_declaration_names_the_bucket_for_both_sides() {
		let mut world = test_world();
		world.insert_resource(PackageConfig {
			app_name: "beet-site".into(),
			..default()
		});
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Fragment>
				<Stack>
					<S3BucketBlock label="analytics" deploy_versioned=false runtime_write=true object_versioning=true/>
				</Stack>
				<Route path="shared"><Stack stage="shared"/></Route>
			</Fragment>"#,
		);
		let scope = Stack::new("beet-site")
			.with_stage("dev")
			.resolve(&PackageConfig::default());
		let expected = scope.resource_name("analytics");

		/// The tofu json a stack builds.
		fn config_json(world: &mut World, root: Entity) -> String {
			let (.., config) =
				RenderScope::render(world, root).unwrap().finish().unwrap();
			config.to_json_string()
		}
		let stacks = world
			.query::<(Entity, &Stack)>()
			.iter(&world)
			.map(|(entity, stack)| {
				(
					entity,
					stack
						.resolve(&PackageConfig::default())
						.stage()
						.to_string(),
				)
			})
			.collect::<Vec<_>>();
		stacks.len().xpect_eq(2);
		for (root, stage) in stacks {
			let json = config_json(&mut world, root);
			// the deploy side: the bucket lands in the stage stack's config only
			match stage.as_str() as &str {
				"shared" => json.as_str().xnot().xpect_contains("analytics"),
				_ => json.as_str().xpect_contains(&expected),
			};
		}

		// the runtime side: the same composition off the declaration entity
		world
			.query::<&S3BucketBlock>()
			.single(&world)
			.unwrap()
			.bucket_name(&scope)
			.xpect_eq(expected.as_str());
		// ..which locally is backed by a workspace directory rather than the
		// remote bucket
		attached_local_dir(&mut world).xpect_eq(
			ServiceAccess::local_store_dir(&expected)
				.unwrap()
				.into_abs(),
		);
	}

	/// The analytics rollup stack the site entry declares end to end: the
	/// events table, the archive bucket, the invoke-only function, and the
	/// timer that drives it, plus the job naming its two stores.
	///
	/// The deploy has to RENDER, not just spawn: an unpointed schedule and a
	/// hostname on a gateway-less function are both render-time failures, and a
	/// stack whose tags resolved to nothing deploys green with no timer in it.
	#[beet_core::test]
	fn the_rollup_declares_its_stores_its_timer_and_its_job() {
		let mut world = test_world();
		world.insert_resource(PackageConfig {
			app_name: "beet-site".into(),
			..default()
		});
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Fragment>
				<Route path="jobs" {HttpServer}>
					<Router>
						<Route path="rollup" {AnalyticsRollupJob{archive: $archive}}/>
					</Router>
				</Route>
				<Stack>
					<DynamoTableBlock label="events" {PackageTableStore}/>
					<S3BucketBlock bx:ref="archive" label="archive" deploy_versioned=false runtime_write=true object_versioning=true/>
					<!-- the package store the job boots from, deploy-versioned like
					     every served store: the job dispatches a route of the same
					     document the site serves -->
					<S3BucketBlock label="package" {PackageStoreBlock}/>
					<LambdaJobBlock bx:ref="rollup_fn" label="rollup" exec_route="jobs" features="lambda"/>
					<ScheduledJobBlock label="rollup-daily" {InvokeTarget($rollup_fn)} schedule="cron(0 3 * * ? *)" path="rollup"/>
				</Stack>
			</Fragment>"#,
		);
		// the archive is stable across deploys, runtime-writable, versioned: it is the sole raw history
		let mut buckets = world
			.query::<&S3BucketBlock>()
			.iter(&world)
			.map(|bucket| {
				(
					bucket.label().to_string(),
					bucket.runtime_write(),
					bucket.deploy_versioned(),
					bucket.object_versioning(),
				)
			})
			.collect::<Vec<_>>();
		buckets.sort();
		buckets.xpect_eq(vec![
			("archive".to_string(), true, false, true),
			// the package store, versioned per deploy
			("package".to_string(), false, true, false),
		]);
		// nothing but the timer may reach analytics compaction
		world
			.query::<&LambdaBlock>()
			.single(&world)
			.unwrap()
			.http()
			.xpect_false();

		// the job names its archive as its own field, and its tables are the
		// package's designated ones, each the declaration whose name the
		// deploy provisions
		let (job, archive) = world
			.query::<(Entity, &AnalyticsRollupJob)>()
			.single(&world)
			.map(|(job, refs)| (job, refs.archive.unwrap()))
			.unwrap();
		let events = world
			.query_filtered::<Entity, With<PackageTableStore>>()
			.single(&world)
			.unwrap();
		world
			.entity(job)
			.contains::<AnalyticsRollupJob>()
			.xpect_true();
		// the job's `Router` is its own url space, rooted at `/`: the schedule's
		// `path="rollup"` resolves inside it, and the enclosing space — the one a
		// served site dispatches into — cannot reach it at any path.
		let jobs_router = world.entity(job).get::<ChildOf>().unwrap().parent();
		RouteTree::of(&world, jobs_router)
			.unwrap()
			.find(&["rollup"])
			.xpect_some();
		let outer = RouteTree::of(&world, router).unwrap();
		outer.find(&["rollup"]).xpect_none();
		outer.find(&["jobs", "rollup"]).xpect_none();
		let stack = Stack::default().resolve(&PackageConfig {
			app_name: "beet-site".into(),
			..default()
		});
		world
			.entity(events)
			.get::<DynamoTableBlock>()
			.unwrap()
			.table_name(&stack)
			.xpect_eq("beet-site--dev--events");
		world
			.entity(archive)
			.get::<S3BucketBlock>()
			.unwrap()
			.label()
			.as_str()
			.xpect_eq("archive");

		// ..and the whole stack renders, which is where an unpointed schedule or
		// an unlowerable grant fails
		let root = world
			.query_filtered::<Entity, With<Stack>>()
			.single(&world)
			.unwrap();
		RenderScope::render(&mut world, root)
			.unwrap()
			.finish()
			.unwrap()
			.xmap(|(.., config)| config)
			.to_json_string()
			.as_str()
			.xpect_contains("aws_scheduler_schedule")
			.xpect_contains("cron(0 3 * * ? *)")
			// the job writes the table, its index slots included, and the
			// archive, which is versioned
			.xpect_contains(r#""name":"beet-site--dev--events""#)
			.xpect_contains("table/beet-site--dev--events/index/*")
			.xpect_contains("beet-site--dev--archive")
			.xpect_contains("s3:PutObject")
			.xpect_contains("aws_s3_bucket_versioning")
			// a job sweeps a store rather than answering a request, so it takes
			// the long timeout a served function has no use for
			.xpect_contains(r#""timeout":900"#)
			// an invoke-only function publishes nothing
			.xnot()
			.xpect_contains("aws_apigatewayv2")
			// ..and no bucket holds analytics any more
			.xnot()
			.xpect_contains("beet-site--dev--analytics");
	}

	/// `deploy` and `destroy` run the groups their `<DeployRoutes/>` names by
	/// `$ref`, the shape `site/main.bsx` declares, its `bx:cfg` fragment
	/// included.
	///
	/// REGRESSION: a template's entity props were built unmapped, so the site's
	/// `deploy` named an unrelated entity and refused, `85v0 is not a
	/// \`Group\``, before its first step.
	#[beet_core::test]
	fn deploy_routes_run_their_declared_groups() {
		for (open, close) in [
			("<Fragment>", "</Fragment>"),
			// a condition this test binary satisfies, so the fragment builds
			(r#"<Fragment bx:cfg="!feature:nope">"#, "</Fragment>"),
		] {
			let mut world = test_world();
			let router = router(&mut world);
			spawn_markup(
				&mut world,
				router,
				&format!(
					r#"<Route path="site"><Stack>{open}
						<Group bx:ref="up"><TofuApply layer="storage"/><TofuApply/></Group>
						<Group bx:ref="down"><TofuDestroy/></Group>
						<DeployRoutes deploy={{$up}} destroy={{$down}}/>
					{close}</Stack></Route>"#
				),
			);
			let groups = world
				.query::<&RunGroup<Request, Response>>()
				.iter(&world)
				.map(|run| run.group.unwrap())
				.collect::<Vec<_>>();
			groups.len().xpect_eq(2);
			for group in groups {
				world.entity(group).contains::<Group>().xpect_true();
			}
		}
	}

	/// The `shared`-stage stack, the shape the site entry declares: its verb
	/// routes nest under the `shared/` prefix, the assets bucket resolves the
	/// shared stack by ancestry (`beet-site--shared--assets`), and the app name
	/// comes from the app's own `<PackageConfig/>` rather than a prop.
	///
	/// The stage rides the `<Stack>` COMPONENT, registered in every native
	/// build, so a binary that linked no deploy templates still reads `shared`
	/// off the tree. A stage on a template prop is absent exactly when the
	/// template is, which is a lean binary quietly resolving the stage stack.
	#[beet_core::test]
	fn shared_stack_prefixes_verbs_and_names_bucket() {
		let mut world = test_world();
		world.insert_resource(PackageConfig {
			app_name: "beet-site".into(),
			..default()
		});
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Route path="shared">
				<Stack stage="shared">
					<S3BucketBlock bx:ref="assets" label="assets" deploy_versioned=false public_read=true force_destroy=false/>
					<Group bx:ref="deploy_up"><TofuApply/></Group>
					<Group bx:ref="deploy_down"><StackTeardown/><TofuDestroy/></Group>
					<DeployRoutes deploy={$deploy_up} destroy={$deploy_down}/>
					<Route path="push" {ExchangeSequence}>
						<StoreSync src="fs:site/assets" dest={$assets}/>
					</Route>
					<Route path="pull" {ExchangeSequence}>
						<StoreSync src={$assets} dest="fs:site/assets" anonymous=true/>
					</Route>
				</Stack>
			</Route>"#,
		);
		let tree = world.entity(router).get::<RouteTree>().unwrap();
		tree.find(&["shared", "validate"]).xpect_some();
		tree.find(&["shared", "apply"]).xpect_some();
		// the two lifecycle verbs, which run the groups declared beside them
		tree.find(&["shared", "deploy"]).xpect_some();
		tree.find(&["shared", "destroy"]).xpect_some();
		tree.find(&["shared", "push"]).xpect_some();
		tree.find(&["shared", "pull"]).xpect_some();
		// the bucket block resolves the shared-stage stack by ancestry, while
		// local service access attaches the filesystem backend
		world
			.query::<&S3BucketBlock>()
			.single(&world)
			.unwrap()
			.bucket_name(
				&Stack::new("beet-site")
					.with_stage("shared")
					.resolve(&PackageConfig::default()),
			)
			.xpect_eq("beet-site--shared--assets");
		attached_local_dir(&mut world).xpect_eq(
			ServiceAccess::local_store_dir("beet-site--shared--assets")
				.unwrap()
				.into_abs(),
		);
		// ..and the syncs name the declaration itself, either way round
		let bucket =
			world.query_filtered_once::<Entity, With<S3BucketBlock>>()[0];
		let local = StoreUri::parse("fs:site/assets").unwrap();
		let push = (Some(local.clone().into()), Some(bucket.into()));
		let pull = (Some(bucket.into()), Some(local.into()));
		for sync in [push, pull] {
			world
				.query::<&StoreSync>()
				.iter(&world)
				.filter(|found| (found.src.clone(), found.dest.clone()) == sync)
				.count()
				.xpect_eq(1);
		}
	}

	/// A host template that OWNS its `Router` (the router is inside the bundle
	/// rather than an ancestor in the entry), the shape whose slot content
	/// reparents under that router only after slot resolution.
	#[template]
	pub fn SlottedHost() -> impl Bundle {
		(CliServer::default(), children![(
			Stack::default(),
			Router::with_defaults(),
			children![Validate, Plan, SlotTarget::new()],
		)])
	}

	/// A router-owning host's routes AND the ones an entry declares in its slot
	/// both land in the tree, which is the whole point of the slot: an entry
	/// gets the host's verbs for free and adds its own beside them.
	///
	/// REGRESSION: slot content registered its routes BEFORE the splice
	/// reparented it under the host's router, and they landed in the enclosing
	/// url space instead. Every slotted route in such an entry 404'd while
	/// `validate`/`plan` — declared in the same bundle, so never reparented —
	/// worked, which is what made it look like a problem with the entry rather
	/// than with the host. `SpawnTemplate` now wakes the route-tree rebuild.
	#[beet_core::test]
	fn host_mounts_slotted_routes() {
		let mut app = test_app();
		app.install_types::<SlottedHost>();
		let world = app.world_mut();
		world.insert_resource(PackageConfig {
			app_name: "beetmash".into(),
			..default()
		});
		let router = router(world);
		spawn_markup(
			world,
			router,
			r#"<SlottedHost>
				<Route path="deploy" {ExchangeSequence}>
					<TofuApply/>
				</Route>
				<Route path="audit" {ExchangeSequence}>
					<TofuApply/>
				</Route>
			</SlottedHost>"#,
		);
		let host = world
			.query_filtered::<Entity, With<Stack>>()
			.single(world)
			.unwrap();
		let tree = RouteTree::of(world, host).unwrap();
		tree.find(&["validate"]).xpect_some();
		tree.find(&["deploy"]).xpect_some();
		tree.find(&["audit"]).xpect_some();
	}

	/// A Lightsail site bakes NO package store uri, and the omission is the whole
	/// point: everything the block is given renders into `user_data`, which
	/// terraform cannot update in place, so a per-deploy value there would
	/// rebuild the box on every code-only deploy. The store rides the release
	/// pointer instead, which the unit sources immediately before `exec`.
	///
	/// The lambda beside it is the contrast: its config is baked into an
	/// immutable zip, so it carries the prefix directly.
	#[beet_core::test]
	fn a_lightsail_site_bakes_no_package_store() {
		let mut world = test_world();
		world.insert_resource(PackageConfig {
			app_name: "beet-site".into(),
			..default()
		});
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Stack><LightsailSiteBlock features="aws"/></Stack>"#,
		);
		world
			.query::<&LightsailBlock>()
			.single(&world)
			.unwrap()
			.bootstrap()
			.package
			.xpect_none();
	}

	/// A compute that bakes the uri it boots from reads it off the stack's
	/// `{PackageStoreBlock}` declaration once the document settles, so the
	/// declaration may follow the compute in the document, and the uri it bakes
	/// is the store's own composition nested under this launch's id.
	#[beet_core::test]
	fn a_compute_bakes_the_package_store_it_settles_against() {
		let mut world = test_world();
		world.insert_resource(PackageConfig {
			app_name: "beet-site".into(),
			..default()
		});
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Stack>
				<LambdaSiteBlock features="lambda"/>
				<S3BucketBlock label="package" {PackageStoreBlock}/>
			</Stack>"#,
		);
		let deploy_id = *world.resource::<Deployment>().deploy_id();
		world
			.query_filtered::<&BuildArtifact, With<LambdaBlock>>()
			.single(&world)
			.unwrap()
			.process()
			.to_string()
			.xpect_contains(format!(
				"--package=s3://beet-site--dev--package/{deploy_id}/package"
			));
	}

	/// A site package with no beet crates of its own builds out of a sibling
	/// checkout, which sits outside its workspace by definition.
	#[beet_core::test]
	fn a_site_builds_out_of_a_sibling_checkout() {
		let mut world = test_world();
		world.insert_resource(PackageConfig {
			app_name: "beet-site".into(),
			..default()
		});
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Stack>
				<LambdaSiteBlock features="lambda" workspace_dir="../beet"/>
				<S3BucketBlock label="package" {PackageStoreBlock}/>
			</Stack>"#,
		);
		let sibling = AbsPath::workspace_root().parent().unwrap().join("beet");
		world
			.query_filtered::<&BuildArtifact, With<LambdaBlock>>()
			.single(&world)
			.unwrap()
			.artifact_path()
			.starts_with(sibling.as_str())
			.xpect_true();
	}

	/// ..and a stack shipping such a compute without declaring a package store is
	/// told what to declare, where the document settles rather than at deploy.
	#[beet_core::test]
	#[should_panic = "no package store declared"]
	fn a_compute_without_a_package_store_is_an_error() {
		let mut world = test_world();
		world.insert_resource(PackageConfig {
			app_name: "beet-site".into(),
			..default()
		});
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Stack><LambdaSiteBlock features="lambda"/></Stack>"#,
		);
	}

	/// The apply layer coerces from markup, so a deploy route can author its
	/// layered applies (`layer="storage"` before the content sync, a bare full
	/// apply after it) as the same tag.
	#[beet_core::test]
	fn tofu_apply_layer_prop() {
		let mut world = test_world();
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Fragment><TofuApply layer="storage"/><TofuApply/></Fragment>"#,
		);
		world
			.query::<&TofuApply>()
			.iter(&world)
			.map(|apply| apply.layer.as_ref().cloned())
			.collect::<Vec<_>>()
			.xpect_eq(vec![Some(SmolStr::new("storage")), None]);
	}
}
