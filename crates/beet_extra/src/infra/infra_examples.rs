//! The infra examples' wiring for the `beet` binary.
//!
//! The infra examples (`examples/infra/*.bsx`) run through the one binary, ie
//! `beet --entry=examples/infra/lambda.bsx deploy`. Every deploy block, action
//! and verb registers upstream in beet_infra's [`InfraPlugin`], authored by
//! tag (`<LambdaBlock/>`, `<S3BucketBlock/>`); this module adds the one thing
//! only the examples use, [`StateBackendToggle`], the router middleware an
//! example switching state backends per launch declares.
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_infra::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;

/// Adds the [`InfraPlugin`] runtime and [`StateBackendToggle`], so a loaded
/// `examples/infra/*.bsx` entry resolves its tags and its
/// `deploy`/`sync`/`destroy` routes run.
pub struct InfraExamplesPlugin;

impl Plugin for InfraExamplesPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<InfraPlugin>()
			.register_type::<StateBackendToggle>();
	}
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

#[cfg(test)]
mod test {
	use super::*;
	use beet_scene::prelude::*;

	fn test_world() -> World { core::mem::take(test_app().world_mut()) }

	/// The `App` a [`test_world`] is taken from, for a test adding its own
	/// templates first.
	fn test_app() -> App {
		App::new().with_plugins((
			AsyncPlugin,
			TemplatePlugin,
			RecordPlugin,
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

	/// The Worker example declares its package store once, an R2 bucket
	/// above its verbs that the Worker binds, so every push and both Worker
	/// steps find it, a native compute would read it over the S3 api by its
	/// own uri, and the Worker reads it through the binding wrangler bound.
	#[beet_core::test]
	fn the_worker_example_declares_its_package_store() {
		let source = fs_ext::read_to_string(
			WsPath::from(fwd_path!("examples/infra/cloudflare_workers.bsx"))
				.into_abs(),
		)
		.unwrap();
		let mut world = test_world();
		world.init_resource::<RuntimeConfig>();
		let router = router(&mut world);
		spawn_markup(&mut world, router, &source);
		let actions = world
			.query_filtered::<Entity, Or<(
				With<CloudflareWorkerDeployAction>,
				With<WranglerDevServe>,
				With<PackagePush>,
			)>>()
			.iter(&world)
			.collect::<Vec<_>>();
		actions.len().xpect_eq(4);
		for action in actions {
			let decl = world
				.with_state::<PackageStoreQuery, _>(|package_stores| {
					package_stores.get(action)
				})
				.unwrap();
			decl.root().to_string().xpect_eq(
				"s3://hello-workers--dev--package?endpoint=https://0123456789abcdef0123456789abcdef.r2.cloudflarestorage.com&region=auto&profile=package",
			);
			world
				.get::<R2BucketRefs>(decl.entity())
				.unwrap()
				.iter()
				.filter(|worker| {
					world.get::<CloudflareWorkerBlock>(*worker).is_some()
				})
				.count()
				.xpect_eq(1);
		}
	}

	/// The Worker example's `local` verb serves beetmania's published release
	/// through the Worker under `wrangler dev`: its pages render, the browser
	/// runtime the release ships is served whole, its wasm larger than any
	/// buffering host answers, and a missing file is a `404`.
	/// Run while `beet --entry=examples/infra/cloudflare_workers.bsx local`
	/// serves.
	///
	/// REGRESSION: a miss through the Worker's R2 binding was a plain error,
	/// so the package mount answered it `500`.
	#[ignore = "needs the example's `local` verb serving on 8787"]
	#[beet_core::test(timeout_ms = 120_000)]
	async fn serves_beetmania_under_wrangler_dev() {
		let origin = format!("http://localhost:{}", WranglerDevServe::PORT);
		for (path, expected) in [
			("/", "Beetmania"),
			("/guides/growing", "Beetmania"),
			("/runtime/beet-ui/browser/main.js", "wasm"),
		] {
			Request::get(format!("{origin}{path}"))
				.send()
				.await
				.unwrap()
				.into_result()
				.await
				.unwrap()
				.text()
				.await
				.unwrap()
				.xpect_contains(expected);
		}
		// over the 6 MB a function's response holds, streamed from the bucket at
		// the length it declares, which a compressed reply does not
		let wasm =
			Request::get(format!("{origin}/runtime/beet-ui/browser/main.wasm"))
				.with_header_raw("accept-encoding", "identity")
				.send()
				.await
				.unwrap()
				.into_result()
				.await
				.unwrap();
		wasm.headers()
			.first_raw("content-type")
			.unwrap()
			.xpect_eq("application/wasm");
		let length = wasm
			.headers()
			.first_raw("content-length")
			.unwrap()
			.parse::<usize>()
			.unwrap();
		let bytes = wasm.bytes().await.unwrap();
		bytes
			.len()
			.xpect_eq(length)
			.xpect_greater_than(6 * 1024 * 1024);
		bytes.starts_with(b"\0asm").xpect_true();
		Request::get(format!("{origin}/package/no/such.js"))
			.send()
			.await
			.unwrap()
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
	}

	/// What a page served by a thin runtime loads leaves the Worker with the
	/// headers it needs: the runtime a script, and the document its scripts run
	/// in under the policy that walls them off, each cached for good since its
	/// address changes with what it holds.
	///
	/// Run as [`serves_beetmania_under_wrangler_dev`] is.
	#[ignore = "needs the example's `local` verb serving on 8787"]
	#[beet_core::test(timeout_ms = 120_000)]
	async fn passes_a_thin_pages_headers_under_wrangler_dev() {
		let origin = format!("http://localhost:{}", WranglerDevServe::PORT);
		let get = async |path: &str| {
			Request::get(format!("{origin}{path}"))
				.send()
				.await
				.unwrap()
				.into_result()
				.await
				.unwrap()
		};
		let page = get("/").await.text().await.unwrap();
		// the text of the page between `start` and the next `end`
		let between = |start: &str, end: &str| {
			let (_, rest) = page.split_once(start).unwrap();
			rest.split_once(end).unwrap().0.to_string()
		};
		let runtime = between("<script type=\"module\" src=\"", "\"")
			.replace("&amp;", "&");
		runtime.xref().xpect_contains("/runtime/beet-thin/");
		let runtime = get(&runtime).await;
		runtime
			.parts
			.headers
			.first_raw("content-type")
			.unwrap()
			.xpect_contains("javascript");
		runtime
			.parts
			.headers
			.first_raw("cache-control")
			.unwrap()
			.xpect_contains("immutable");
		let sandbox = get(&between("\"sandbox\":\"", "\"")).await;
		sandbox
			.parts
			.headers
			.first_raw("cache-control")
			.unwrap()
			.xpect_contains("immutable");
		sandbox
			.parts
			.headers
			.first_raw("content-security-policy")
			.unwrap()
			.xpect_starts_with("default-src 'none'")
			.xpect_contains("sandbox allow-scripts");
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
			world.init_resource::<RuntimeConfig>();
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

	/// A box's ssh host key never renders: not into its `user_data`,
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
		world.insert_resource(RuntimeConfig {
			package: package_name!("beet-site"),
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
			r#"<Stack {(CloudflareAccount("account"), CloudflareZone{domain:"example.org", id:"zone"})}>
				<S3BucketBlock label="package" {PackageStoreBlock}/>
				<SecretBlock bx:ref="ssh_host_key" label="ssh-host-key" env="BEET_SSH_HOST_KEY"/>
				<LightsailBlock allow_ssh=true exec_route="serve" {ReadsSecrets([$entity:ssh_host_key])}>
					<DnsRecord authority="example.org" proxied=true stage="prod"/>
					<DnsRecord authority="dev.example.org" proxied=true stage="dev"/>
				</LightsailBlock>
			</Stack>"#,
		);
		let mut renders = Vec::new();
		for stage in ["dev", "prod"] {
			let scopes = RenderScope::render_all_at(
				&mut world,
				&StageName::parse(stage).unwrap(),
			)
			.unwrap();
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
		world.insert_resource(RuntimeConfig {
			package: package_name!("bucket-example"),
			..default()
		});
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Route path="run" {ExchangeSequence}>
				<S3BucketBlock label="my-bucket"/>
			</Route>"#,
		);
		world
			.query::<&S3BucketBlock>()
			.single(&world)
			.unwrap()
			.bucket_name(&Stack::default().resolve(&RuntimeConfig {
				package: package_name!("bucket-example"),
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
			r#"<Stack name="bucket-example" stage="staging">
				<Route path="run" {ExchangeSequence}>
					<S3BucketBlock label="my-bucket"/>
				</Route>
			</Stack>"#,
		);
		world
			.query::<&S3BucketBlock>()
			.single(&world)
			.unwrap()
			.bucket_name(
				&Stack::new(stack_name!("bucket-example"))
					.with_stage(StageName::parse("staging").unwrap())
					.resolve(&RuntimeConfig::default()),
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
	/// `site/main.bsx` declared no package name, so the runtime fell back to the
	/// kebab-cased title and wrote to `beet--<stage>--analytics`, a store the
	/// deploy never creates. Every event on the live site failed with a DynamoDB
	/// `ResourceNotFoundException` while the site served perfectly and the
	/// summary reported `0 events` on a green deploy. The backend has changed;
	/// the way two independent derivations disagree has not.
	#[beet_core::test]
	fn one_declaration_names_the_bucket_for_both_sides() {
		let mut world = test_world();
		world.insert_resource(RuntimeConfig {
			package: package_name!("beet-site"),
			..default()
		});
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Entity>
				<Stack>
					<S3BucketBlock label="analytics" runtime_write=true object_versioning=true/>
				</Stack>
				<Route path="shared"><Stack stage="shared"/></Route>
			</Entity>"#,
		);
		let scope = Stack::new(stack_name!("beet-site"))
			.with_stage(StageName::DEV)
			.resolve(&RuntimeConfig::default());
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
						.resolve(&RuntimeConfig::default())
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
	/// events table, the archive bucket, the invoke-only function, the timer
	/// that drives it, and the job's route, run inside the tables.
	///
	/// The deploy has to RENDER, not just spawn: an unpointed schedule and a
	/// hostname on a gateway-less function are both render-time failures, and a
	/// stack whose tags resolved to nothing deploys green with no timer in it.
	#[beet_core::test]
	fn the_rollup_declares_its_stores_its_timer_and_its_job() {
		let mut world = test_world();
		world.insert_resource(RuntimeConfig {
			package: package_name!("beet-site"),
			..default()
		});
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Entity>
				<Route path="jobs" {HttpServer}>
					<Router>
						<Route path="analytics/rollup" {AnalyticsRollupJob{archive: $entity:archive}}/>
					</Router>
				</Route>
				<Stack>
					<DynamoTableBlock bx:ref="events" label="events" {PackageTableStore}/>
					<S3BucketBlock bx:ref="archive" label="archive" runtime_write=true object_versioning=true/>
					<!-- the package store the job boots from, deploy-versioned like
					     every served store: the job dispatches a route of the same
					     document the site serves -->
					<S3BucketBlock label="package" {PackageStoreBlock}/>
					<LambdaBlock bx:ref="rollup_fn" label="rollup" http=false timeout_secs=900 exec_route="jobs" {Reaches([$entity:events, $entity:archive])}/>
					<ScheduledJobBlock label="rollup-daily" {ComputeRef($entity:rollup_fn)} schedule="0 3 * * *" path="analytics/rollup"/>
				</Stack>
			</Entity>"#,
		);
		// the archive is stable across deploys, runtime-writable, versioned: it is the sole raw history
		let mut buckets = world
			.query::<&S3BucketBlock>()
			.iter(&world)
			.map(|bucket| {
				(
					bucket.label().to_string(),
					bucket.runtime_write(),
					bucket.object_versioning(),
				)
			})
			.collect::<Vec<_>>();
		buckets.sort();
		buckets.xpect_eq(vec![
			("archive".to_string(), true, true),
			// the package store, content addressed
			("package".to_string(), false, false),
		]);
		// nothing but the timer may reach analytics compaction
		world
			.query::<&LambdaBlock>()
			.single(&world)
			.unwrap()
			.http()
			.xpect_false();

		// the job names its archive as its own field and runs inside the
		// package's tables. Its `Router` is its own url space, rooted at `/`:
		// the schedule's `path="analytics/rollup"`, the path the analytics
		// collections grant, resolves inside it, and the enclosing space, the
		// one a served site dispatches into, reaches it at no path
		let job = world
			.query_filtered::<Entity, With<PartitionAction>>()
			.single(&world)
			.unwrap();
		let archive = world
			.entity(job)
			.get::<AnalyticsRollupJob>()
			.unwrap()
			.archive
			.unwrap();
		let events = world
			.query_filtered::<Entity, With<PackageTableStore>>()
			.single(&world)
			.unwrap();
		let jobs_router = world.entity(job).get::<ChildOf>().unwrap().parent();
		RouteTree::of(&world, jobs_router)
			.unwrap()
			.find(&["analytics", "rollup"])
			.xpect_some();
		let outer = RouteTree::of(&world, router).unwrap();
		for path in [
			&["rollup"][..],
			&["jobs", "rollup"],
			&["analytics", "rollup"],
			&["site", "analytics", "rollup"],
		] {
			outer.find(path).xpect_none();
		}
		let stack = Stack::default().resolve(&RuntimeConfig {
			package: package_name!("beet-site"),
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
			("<Entity>", "</Entity>"),
			// a condition this test binary satisfies, so the fragment builds
			(r#"<Entity bx:cfg="!feature:nope">"#, "</Entity>"),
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
						<DeployRoutes deploy=$entity:up destroy=$entity:down/>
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
	/// shared stack by ancestry (`beet-site--shared--assets`), and the stack's
	/// name comes from the package's own `<RuntimeConfig/>` rather than a prop.
	///
	/// The stage rides the `<Stack>` COMPONENT, registered in every native
	/// build, so a binary that linked no deploy templates still reads `shared`
	/// off the tree. A stage on a template prop is absent exactly when the
	/// template is, which is a lean binary quietly resolving the stage stack.
	#[beet_core::test]
	fn shared_stack_prefixes_verbs_and_names_bucket() {
		let mut world = test_world();
		world.insert_resource(RuntimeConfig {
			package: package_name!("beet-site"),
			..default()
		});
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Route path="shared">
				<Stack stage="shared">
					<S3BucketBlock bx:ref="assets" label="assets" public_read=true force_destroy=false/>
					<Group bx:ref="deploy_up"><TofuApply/></Group>
					<Group bx:ref="deploy_down"><StackTeardown/><TofuDestroy/></Group>
					<DeployRoutes deploy=$entity:deploy_up destroy=$entity:deploy_down/>
					<Route path="push" {ExchangeSequence}>
						<StoreSync src="fs:site/assets" dest=$entity:assets/>
					</Route>
					<Route path="pull" {ExchangeSequence}>
						<StoreSync src=$entity:assets dest="fs:site/assets" anonymous=true/>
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
				&Stack::new(stack_name!("beet-site"))
					.with_stage(StageName::SHARED)
					.resolve(&RuntimeConfig::default()),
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
			children![
				route::new("validate", Validate),
				route::new("plan", Plan),
				SlotTarget::new()
			],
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
		world.insert_resource(RuntimeConfig {
			package: package_name!("beetmash"),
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

	/// A Lightsail site bakes NO release, and the omission is the whole point:
	/// everything the block is given renders into `user_data`, which terraform
	/// cannot update in place, so a per-release value there would rebuild the
	/// box on every code-only deploy. The release rides the bootstrap pointer
	/// instead, which the unit sources immediately before `exec`.
	#[beet_core::test]
	fn a_lightsail_site_bakes_no_release() {
		let mut world = test_world();
		world.insert_resource(RuntimeConfig {
			package: package_name!("beet-site"),
			..default()
		});
		let router = router(&mut world);
		spawn_markup(
			&mut world,
			router,
			r#"<Stack><LightsailBlock exec_route="serve"/></Stack>"#,
		);
		let bootstrap = world
			.query::<&LightsailBlock>()
			.single(&world)
			.unwrap()
			.bootstrap()
			.clone();
		bootstrap.package.xpect_none();
		bootstrap.package_cid.xpect_none();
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
			r#"<Entity><TofuApply layer="storage"/><TofuApply/></Entity>"#,
		);
		world
			.query::<&TofuApply>()
			.iter(&world)
			.map(|apply| apply.layer.as_ref().cloned())
			.collect::<Vec<_>>()
			.xpect_eq(vec![Some(SmolStr::new("storage")), None]);
	}
}
