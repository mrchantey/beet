use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Builds the environment this route sits in where it is built, then proves
/// every tool and device it declares from inside, refusing with all that is
/// missing.
///
/// ```sh
/// beet --entry=examples/infra/environments.bsx sandbox provision
/// ```
#[action]
#[derive(Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn ProvisionEnvironment(
	cx: ActionContext<Request>,
) -> Result<Response> {
	let (spec, engine) = EnvironmentRun::resolve(&cx.caller).await?;
	let started = Instant::now();
	engine.provision(&spec).await?;
	Response::ok()
		.with_body(format!(
			"provisioned {} on {} in {:.1?}\n",
			spec.name(),
			engine.id(),
			started.elapsed()
		))
		.xok()
}

/// Runs a command in the environment this route sits in, the request's body
/// its stdin and its stdout the answer, both streamed as it runs, so a
/// process speaking a protocol over its stdio (ACP) is driven through it,
/// and its stderr this process's own. A command exiting nonzero fails the
/// route once its output is through, and one whose answer is dropped is
/// killed with all it started.
///
/// ```sh
/// beet --entry=examples/infra/environments.bsx container run --cwd=. -- cargo test -p beet_infra
/// ```
#[action]
#[derive(Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn RunInEnvironment(
	/// The directory the command starts in, a path on the machine at the same path
	/// inside, by default the environment's home.
	#[param]
	cwd: Option<AbsPath>,
	/// The command and its arguments, everything after `--`.
	#[param]
	nested_args: Vec<String>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let Some((command, args)) = nested_args.split_first() else {
		bevybail!("a command is required after `--`, ie `run -- cargo test`");
	};
	let (spec, engine) = EnvironmentRun::resolve(&cx.caller).await?;
	let mut process = ChildProcess::new(command.as_str())
		.with_args(args.iter().map(String::as_str));
	if let Some(cwd) = cwd {
		process = process.with_cwd(cwd);
	}
	let (_, input) = cx.take().into_parts();
	engine
		.start(&spec, &process)
		.await?
		.into_body(input)
		.xmap(|body| Response::ok().with_body(body))
		.xok()
}

/// The environment actions' shared resolution.
struct EnvironmentRun;

impl EnvironmentRun {
	/// The environment `caller` sits in and its engine.
	async fn resolve(
		caller: &AsyncEntity,
	) -> Result<(EnvironmentSpec, EnvironmentEngine)> {
		caller
			.with_state::<EnvironmentQuery, _>(|entity, query| {
				query.resolve(entity)
			})
			.await?
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// Calls `action` beneath an environment on `engine` including
	/// `fragment`.
	async fn call_on(
		engine: impl Bundle,
		environment: Environment,
		fragment: Fragment,
		action: impl Bundle,
		request: Request,
	) -> Result<Response> {
		let mut world = InfraPlugin::world();
		let environment =
			world.spawn((environment, engine, children![fragment])).id();
		world
			.spawn((action, ChildOf(environment)))
			.run_async_then(move |entity| async move {
				entity.call::<Request, Response>(request).await
			})
			.await
	}

	/// Calls `action` beneath a direct environment including `fragment`.
	async fn call(
		fragment: Fragment,
		action: impl Bundle,
		request: Request,
	) -> Result<Response> {
		call_on(DirectEngine, environment(), fragment, action, request).await
	}

	/// An environment in the temp dir, reaching the network, its processes
	/// finding the machine's own tools.
	fn environment() -> Environment {
		Environment::new("test", AbsPath::new(std::env::temp_dir()).unwrap())
			.with_network(Network::Open)
			.with_env("PATH", "/usr/bin:/bin")
	}

	/// Stdout is the answer, and a failing command fails the route after it.
	#[beet_core::test]
	async fn runs_a_command() {
		call(
			default(),
			RunInEnvironment,
			Request::from_cli_str("-- sh -c 'echo hi'"),
		)
		.await
		.unwrap()
		.unwrap_str()
		.await
		.xpect_eq("hi\n");
		call(
			default(),
			RunInEnvironment,
			Request::from_cli_str("-- sh -c 'echo partial; exit 3'"),
		)
		.await
		.unwrap()
		.text()
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("exited 3");
	}

	/// Provision names every tool that does not answer, at once.
	#[beet_core::test]
	async fn provision_refuses_a_missing_tool() {
		call(
			Fragment {
				name: "absent".into(),
				tools: vec![
					Tool::new("present", ["true"]),
					Tool::new("first", ["false"]),
					Tool::new("second", ["sh", "-c", "exit 2"]),
				],
				..default()
			},
			ProvisionEnvironment,
			Request::get("/"),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("lacks: tool first, tool second");
	}

	/// Each engine a case runs on, as the component landing it.
	#[derive(Debug, Clone, Copy, PartialEq)]
	enum Engine {
		Direct,
		#[cfg(all(feature = "env_sandbox", target_os = "linux"))]
		Sandbox,
		Container,
	}

	impl Engine {
		/// Every engine this build holds.
		fn all() -> Vec<Self> {
			vec![
				Self::Direct,
				#[cfg(all(feature = "env_sandbox", target_os = "linux"))]
				Self::Sandbox,
				Self::Container,
			]
		}

		/// The fragment every case includes: the tools it drives inside, and
		/// an image holding them for `container`.
		fn fragment() -> Fragment {
			Fragment {
				name: "engine-cases".into(),
				tools: vec![
					Tool::new("cat", ["cat", "--version"]),
					Tool::new("bash", ["bash", "--version"]),
					Tool::new("socat", ["socat", "-V"]),
				],
				containerfile: "FROM docker.io/library/debian:trixie-slim\nRUN apt-get update \\\n\t&& apt-get install -y --no-install-recommends socat \\\n\t&& rm -rf /var/lib/apt/lists/*"
					.to_string()
					.xsome(),
				..default()
			}
		}

		/// An environment named for the cases, its home and only share `dir`,
		/// reaching the network.
		fn environment(dir: &TempDir) -> Environment {
			Environment::new("engine-cases", dir.path().clone())
				.with_share(dir.path().clone(), true)
				.with_network(Network::Open)
				.with_env("PATH", "/usr/bin:/bin")
		}

		/// Calls `action` beneath `environment` on this engine, building the
		/// container's image first.
		async fn call(
			self,
			environment: Environment,
			action: impl Bundle,
			request: Request,
		) -> Result<Response> {
			match self {
				Self::Direct => {
					call_on(
						DirectEngine,
						environment,
						Self::fragment(),
						action,
						request,
					)
					.await
				}
				#[cfg(all(feature = "env_sandbox", target_os = "linux"))]
				Self::Sandbox => {
					call_on(
						HakoniwaEngine,
						environment,
						Self::fragment(),
						action,
						request,
					)
					.await
				}
				Self::Container => {
					Self::build_image(&environment).await;
					call_on(
						PodmanEngine,
						environment,
						Self::fragment(),
						action,
						request,
					)
					.await
				}
			}
		}

		/// The engine's handle for `spec`, building the container's image
		/// first.
		async fn handle(self, spec: &EnvironmentSpec) -> EnvironmentEngine {
			match self {
				Self::Direct => EnvironmentEngine::new(DirectEngine),
				#[cfg(all(feature = "env_sandbox", target_os = "linux"))]
				Self::Sandbox => EnvironmentEngine::new(HakoniwaEngine),
				Self::Container => {
					Self::build_image(&spec.environment).await;
					EnvironmentEngine::new(PodmanEngine)
				}
			}
		}

		/// Runs `command` in `environment`, answering its stdout.
		async fn run(
			self,
			environment: Environment,
			command: &str,
		) -> Result<String> {
			self.call(
				environment,
				RunInEnvironment,
				Request::from_cli_str(&format!("-- {command}")),
			)
			.await?
			.text()
			.await
		}

		/// Builds the cases' image once a process: every case names it alike,
		/// so the cases share one tag.
		async fn build_image(environment: &Environment) {
			static BUILT: std::sync::OnceLock<()> = std::sync::OnceLock::new();
			if BUILT.get().is_some() {
				return;
			}
			let spec = EnvironmentSpec {
				environment: environment.clone(),
				fragments: vec![Self::fragment()],
				hosts: None,
			};
			EnvironmentEngine::new(PodmanEngine)
				.build(&spec)
				.await
				.unwrap();
			BUILT.set(()).ok();
		}
	}

	/// Whether `holds` answers true within `secs`, asked every 100ms.
	async fn within(secs: u64, holds: impl AsyncFn() -> bool) -> bool {
		let started = Instant::now();
		while started.elapsed() < Duration::from_secs(secs) {
			if holds().await {
				return true;
			}
			time_ext::sleep_millis(100).await;
		}
		false
	}

	/// A share a case reads back on the machine.
	fn read(dir: &TempDir, name: &str) -> String {
		fs_ext::read_to_string(dir.path().join(name)).unwrap_or_default()
	}

	/// A closed network reaches nothing, not even the machine's loopback, where
	/// an open one does; `direct` refuses to close it.
	// the first case to reach `container` builds its image
	#[beet_core::test(timeout_ms = 300_000)]
	async fn closes_the_network() {
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let port = listener.local_addr().unwrap().port();
		let connect = format!(
			"bash -c 'exec 3<>/dev/tcp/127.0.0.1/{port} && echo reached'"
		);
		for engine in Engine::all() {
			let dir = TempDir::new().unwrap();
			let open = Engine::environment(&dir);
			engine
				.run(open.clone(), &connect)
				.await
				.unwrap()
				.xpect_eq("reached\n");
			let closed =
				engine.run(open.with_network(Network::Closed), &connect);
			match engine {
				Engine::Direct => closed
					.await
					.unwrap_err()
					.to_string()
					.xpect_contains("cannot carry: a closed network"),
				_ => closed
					.await
					.unwrap_err()
					.to_string()
					.xpect_contains("exited 1"),
			};
		}
	}

	/// A network closed but for the gateway reaches its socket and nothing
	/// else; `direct` refuses it.
	// the first case to reach `container` builds its image
	#[beet_core::test(timeout_ms = 300_000)]
	async fn reaches_the_gateway_alone() {
		use std::io::Read;
		use std::io::Write;
		let gate = TempDir::new().unwrap();
		let socket = gate.path().join("gate.sock");
		let listener =
			std::os::unix::net::UnixListener::bind(socket.as_str()).unwrap();
		std::thread::spawn(move || {
			for stream in listener.incoming() {
				let mut stream = stream.unwrap();
				let mut asked = String::new();
				stream.read_to_string(&mut asked).ok();
				stream
					.write_all(format!("gate heard {asked}").as_bytes())
					.ok();
			}
		});
		let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let port = tcp.local_addr().unwrap().port();
		for engine in Engine::all() {
			let dir = TempDir::new().unwrap();
			let environment =
				Engine::environment(&dir).with_network(Network::Gateway {
					socket: socket.clone(),
				});
			let ask =
				format!("sh -c 'printf ping | socat - UNIX-CONNECT:{socket}'");
			let asked = engine.run(environment.clone(), &ask);
			match engine {
				Engine::Direct => {
					asked.await.unwrap_err().to_string().xpect_contains(
						format!(
							"cannot carry: a network reaching {socket} alone"
						),
					);
					continue;
				}
				_ => asked.await.unwrap().xpect_eq("gate heard ping"),
			};
			engine
				.run(
					environment,
					&format!("bash -c 'exec 3<>/dev/tcp/127.0.0.1/{port}'"),
				)
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("exited 1");
		}
	}

	/// A writable share lands what is written inside as the machine itself
	/// would write it, and a read only one refuses a write; `direct` refuses
	/// a read only share.
	// the first case to reach `container` builds its image
	#[beet_core::test(timeout_ms = 300_000)]
	async fn shares_with_the_machines_mode() {
		use std::os::unix::fs::MetadataExt;
		for engine in Engine::all() {
			let dir = TempDir::new().unwrap();
			let fixed = TempDir::new().unwrap();
			fs_ext::write(fixed.path().join("kept"), "as it was").unwrap();
			engine
				.run(Engine::environment(&dir), "sh -c 'echo inside > written'")
				.await
				.unwrap();
			read(&dir, "written").xpect_eq("inside\n");
			fs_ext::write(dir.path().join("reference"), "machine").unwrap();
			let metadata = |name: &str| {
				std::fs::metadata(dir.path().join(name).as_str()).unwrap()
			};
			let (written, reference) =
				(metadata("written"), metadata("reference"));
			written.uid().xpect_eq(reference.uid());
			written.gid().xpect_eq(reference.gid());
			(written.mode() & 0o777).xpect_eq(reference.mode() & 0o777);
			let read_only = Engine::environment(&dir)
				.with_share(fixed.path().clone(), false);
			let overwrite = format!(
				"sh -c 'echo overwritten > {}'",
				fixed.path().join("kept")
			);
			let refused = engine.run(read_only, &overwrite);
			match engine {
				Engine::Direct => {
					refused.await.unwrap_err().to_string().xpect_contains(
						format!(
							"cannot carry: the read only share {}",
							fixed.path()
						),
					)
				}
				_ => refused
					.await
					.unwrap_err()
					.to_string()
					.xpect_contains("exited"),
			};
			read(&fixed, "kept").xpect_eq("as it was");
		}
	}

	/// A masked path is empty inside; `direct` refuses to mask.
	// the first case to reach `container` builds its image
	#[beet_core::test(timeout_ms = 300_000)]
	async fn masks_a_path() {
		for engine in Engine::all() {
			let dir = TempDir::new().unwrap();
			let masked = dir.path().join("masked");
			fs_ext::write(masked.join("secret"), "hidden").unwrap();
			let list = format!("ls -A {masked}");
			let listed = engine.run(
				Engine::environment(&dir).with_mask(masked.clone()),
				&list,
			);
			match engine {
				Engine::Direct => {
					listed.await.unwrap_err().to_string().xpect_contains(
						format!("cannot carry: the mask {masked}"),
					);
				}
				_ => {
					(engine, listed.await.unwrap())
						.xpect_eq((engine, String::new()));
				}
			}
			read(&dir, "masked/secret").xpect_eq("hidden");
		}
	}

	/// A run whose caller drops its answer leaves nothing running, a
	/// process it started in the background included.
	// the first case to reach `container` builds its image
	#[beet_core::test(timeout_ms = 300_000)]
	async fn kills_when_its_answer_drops() {
		for engine in Engine::all() {
			let dir = TempDir::new().unwrap();
			let response = engine
				.call(
					Engine::environment(&dir),
					RunInEnvironment,
					Request::from_cli_str(
						"-- sh -c '(while :; do date +%s%N > tick; sleep 0.05; done) & wait'",
					),
				)
				.await
				.unwrap();
			(
				engine,
				within(30, async || !read(&dir, "tick").is_empty()).await,
			)
				.xpect_eq((engine, true));
			drop(response);
			// still once its kill lands, a container's taking longest
			let stilled = within(20, async || {
				let before = read(&dir, "tick");
				time_ext::sleep_millis(300).await;
				read(&dir, "tick") == before
			})
			.await;
			(engine, stilled).xpect_eq((engine, true));
		}
	}

	/// Each engine runs its process in a unit of its own beneath the slice
	/// this process runs in, ie its runner's.
	#[beet_core::test(timeout_ms = 300_000)]
	async fn runs_beneath_its_slice() {
		let slice = EnvironmentUnit::new(&EnvironmentSpec {
			environment: Environment::default(),
			fragments: default(),
			hosts: None,
		})
		.parent()
		.to_string();
		for engine in Engine::all() {
			let dir = TempDir::new().unwrap();
			let spec = EnvironmentSpec {
				environment: Engine::environment(&dir),
				fragments: vec![Engine::fragment()],
				hosts: None,
			};
			let process = engine
				.handle(&spec)
				.await
				.start(&spec, &ChildProcess::new("sleep").with_args(["30"]))
				.await
				.unwrap();
			let scope = process.scope().unwrap().to_string();
			// `systemd-run` makes the scope once started
			let placed = within(10, async || {
				ChildProcess::new("systemctl")
					.with_args(["--user", "show", "--property=Slice", &scope])
					.run_async_stdout()
					.await
					.unwrap_or_default()
					== format!("Slice={slice}\n")
			})
			.await;
			(engine, placed).xpect_eq((engine, true));
		}
	}

	/// Each engine's unit is squeezed a tenth beneath its ceiling and may
	/// swap, where a planned kill's has the ceiling alone and no swap.
	#[beet_core::test(timeout_ms = 300_000)]
	async fn squeezes_beneath_the_ceiling() {
		const MIB: u64 = 1024 * 1024;
		for engine in Engine::all() {
			for (slice, expected) in [
				(None, (Some(180 * MIB), Some(200 * MIB), None)),
				(
					Some(EnvironmentUnit::OOMTEST),
					(None, Some(200 * MIB), Some(0)),
				),
			] {
				let dir = TempDir::new().unwrap();
				let mut environment =
					Engine::environment(&dir).with_memory_mib(200);
				environment.slice = slice.map(SmolStr::from);
				let spec = EnvironmentSpec {
					environment,
					fragments: vec![Engine::fragment()],
					hosts: None,
				};
				let process = engine
					.handle(&spec)
					.await
					.start(&spec, &ChildProcess::new("sleep").with_args(["30"]))
					.await
					.unwrap();
				let scope = process.scope().unwrap().to_string();
				// an unset limit reads `infinity`
				let limits = async || {
					let mut limits = Vec::new();
					for name in ["MemoryHigh", "MemoryMax", "MemorySwapMax"] {
						limits.push(
							ChildProcess::new("systemctl")
								.with_args([
									"--user",
									"show",
									"--value",
									&format!("--property={name}"),
									&scope,
								])
								.run_async_stdout()
								.await
								.unwrap_or_default()
								.trim()
								.parse::<u64>()
								.ok(),
						);
					}
					(limits[0], limits[1], limits[2])
				};
				// `systemd-run` makes the scope once started
				within(10, async || limits().await == expected).await;
				(engine, slice, limits().await)
					.xpect_eq((engine, slice, expected));
			}
		}
	}

	/// Each engine's process is raised above this one, so it is killed first
	/// when the machine runs out of memory, and its unit is killed whole.
	#[beet_core::test(timeout_ms = 300_000)]
	async fn gives_way_before_its_starter() {
		use beet_core::exports::futures_lite::AsyncReadExt;
		for engine in Engine::all() {
			let dir = TempDir::new().unwrap();
			let spec = EnvironmentSpec {
				environment: Engine::environment(&dir),
				fragments: vec![Engine::fragment()],
				hosts: None,
			};
			let unit = EnvironmentUnit::new(&spec);
			let mut process = engine
				.handle(&spec)
				.await
				.start(
					&spec,
					&ChildProcess::new("sh").with_args([
						"-c",
						"cat /proc/self/oom_score_adj; read -r _ || true",
					]),
				)
				.await
				.unwrap();
			// held open, so the unit stands while it is read
			let stdin = process.stdin.take();
			let mut stdout = process.stdout.take().unwrap();
			let mut score = Vec::new();
			let mut byte = [0u8; 1];
			while stdout.read(&mut byte).await.unwrap() == 1 && byte != *b"\n" {
				score.push(byte[0]);
			}
			(engine, String::from_utf8(score).unwrap())
				.xpect_eq((engine, unit.oom_score_adj().to_string()));
			let whole = unit
				.cgroup(process.scope().unwrap())
				.map(|dir| dir.join("memory.oom.group"))
				.and_then(|path| fs_ext::read_to_string(path).ok());
			(engine, whole.as_deref()).xpect_eq((engine, Some("1\n")));
			drop(stdin);
			process.wait().await.unwrap().xpect_eq(0);
		}
	}

	/// A process let go of as it starts, before systemd has made its unit,
	/// leaves no failed unit behind.
	#[beet_core::test(timeout_ms = 300_000)]
	async fn dropped_at_start_leaves_no_unit() {
		for engine in Engine::all() {
			let dir = TempDir::new().unwrap();
			let spec = EnvironmentSpec {
				environment: Engine::environment(&dir),
				fragments: vec![Engine::fragment()],
				hosts: None,
			};
			let handle = engine.handle(&spec).await;
			let mut scopes = Vec::new();
			// let go at once, then a little later each time, so one lands
			// while the unit is made
			for millis in [0, 5, 10, 20, 40, 80] {
				let process = handle
					.start(&spec, &ChildProcess::new("sleep").with_args(["30"]))
					.await
					.unwrap();
				scopes.push(process.scope().unwrap().to_string());
				time_ext::sleep_millis(millis).await;
				drop(process);
			}
			// the guards run apart from this process, so their end is awaited
			let gone = async || {
				ChildProcess::new("systemctl")
					.with_args(
						["--user", "show", "--value", "--property=LoadState"]
							.into_iter()
							.chain(scopes.iter().map(String::as_str)),
					)
					.run_async_stdout()
					.await
					.unwrap_or_default()
					.split_whitespace()
					.all(|state| state == "not-found")
			};
			time_ext::sleep_millis(500).await;
			(engine, within(20, gone).await).xpect_eq((engine, true));
		}
	}

	/// A command over its environment's ceiling is killed in its own unit,
	/// never the machine's, and answered as killed at the ceiling, in the
	/// group a watcher stays quiet about. The answer leaves no failed unit.
	#[beet_core::test(timeout_ms = 300_000)]
	async fn kills_at_the_memory_ceiling() {
		for engine in Engine::all() {
			let dir = TempDir::new().unwrap();
			let err = engine
				.run(
					Engine::environment(&dir)
						.with_memory_mib(256)
						.with_slice(EnvironmentUnit::OOMTEST),
					// `tail` holds a newline free input whole
					"sh -c 'head -c 1G /dev/zero | tail >/dev/null'",
				)
				.await
				.unwrap_err()
				.to_string();
			(engine, err.contains("memory ceiling of 256MiB"))
				.xpect_eq((engine, true));
			err.as_str()
				.xpect_contains("the unit oomtest-engine_cases-");
			let scope = err
				.split_whitespace()
				.find(|word| word.ends_with(".scope"))
				.unwrap();
			let state = ChildProcess::new("systemctl")
				.with_args([
					"--user",
					"show",
					"--value",
					"--property=ActiveState",
					scope,
				])
				.run_async_stdout()
				.await
				.unwrap();
			(engine, state.trim()).xpect_eq((engine, "inactive"));
		}
	}

	/// A process left unread for longer than an idle thread lives still
	/// runs to its end: a sandbox dies with the thread that forked it.
	#[beet_core::test(timeout_ms = 300_000)]
	async fn outlives_its_starting_thread() {
		for engine in Engine::all() {
			let dir = TempDir::new().unwrap();
			let spec = EnvironmentSpec {
				environment: Engine::environment(&dir),
				fragments: vec![Engine::fragment()],
				hosts: None,
			};
			let process = engine
				.handle(&spec)
				.await
				.start(
					&spec,
					&ChildProcess::new("sh")
						.with_args(["-c", "sleep 1; echo woke"]),
				)
				.await
				.unwrap();
			// nothing polls the process, so an idle blocking thread retires
			time_ext::sleep_millis(2500).await;
			let output = process.output().await.unwrap();
			(
				engine,
				output.status,
				String::from_utf8(output.stdout).unwrap(),
			)
				.xpect_eq((engine, 0, "woke\n".to_string()));
		}
	}

	/// The request's body streams into stdin and stdout out as it runs,
	/// each line answered before the next is sent.
	// the first case to reach `container` builds its image
	#[beet_core::test(timeout_ms = 300_000)]
	async fn streams_through_cat() {
		use beet_core::exports::async_channel;
		use beet_net::exports::bytes::Bytes;
		for engine in Engine::all() {
			let dir = TempDir::new().unwrap();
			let (send, recv) = async_channel::unbounded::<Result<Bytes>>();
			let mut body = engine
				.call(
					Engine::environment(&dir),
					RunInEnvironment,
					Request::from_cli_str("-- cat").with_body_stream(recv),
				)
				.await
				.unwrap()
				.body;
			for line in ["ping\n", "pong\n"] {
				send.send(Ok(Bytes::from(line))).await.unwrap();
				body.next()
					.await
					.unwrap()
					.unwrap()
					.xpect_eq(Bytes::from(line));
			}
			drop(send);
			body.next().await.unwrap().xpect_none();
		}
	}

	/// A shell opened beneath an environment runs in it on a terminal of its
	/// own: sized and sized again, a job interrupted, and every job ended
	/// with it. Described to another process it is the same shell there. An
	/// engine that carries no terminal refuses by name.
	#[cfg(target_os = "linux")]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn opens_a_shell() {
		use beet_net::exports::bytes::Bytes;
		/// Reads until `text` was printed, answering all read.
		async fn until(reader: &mut PtyLogReader, text: &str) -> String {
			let mut printed = String::new();
			while !printed.contains(text)
				&& let Some(LogRead::Entries(entries)) =
					reader.next().await.unwrap()
			{
				for entry in entries {
					if let PtyEvent::Output(bytes) = entry.event {
						printed.push_str(&String::from_utf8_lossy(&bytes));
					}
				}
			}
			printed
		}

		for engine in Engine::all() {
			let dir = TempDir::new().unwrap();
			let environment = Engine::environment(&dir);
			let process = ChildProcess::new(TestShell::COMMAND)
				.with_args(TestShell::ARGS)
				.without_launch_env();
			let size = PtySize::new(91, 21).unwrap();
			if engine == Engine::Container {
				let spec = EnvironmentSpec {
					environment,
					fragments: default(),
					hosts: None,
				};
				EnvironmentEngine::new(PodmanEngine)
					.start_pty(&spec, &process, size)
					.await
					.map(|_| ())
					.unwrap_err()
					.to_string()
					.xpect_contains("cannot carry: a terminal");
				continue;
			}
			// the variables each kind of start gives the program
			let mut given = Vec::new();
			for is_described in [false, true] {
				let (process, environment) =
					(process.clone(), environment.clone());
				let mut world =
					(AsyncPlugin, PtySessionPlugin, InfraPlugin).into_world();
				let mut parent = world.spawn(environment);
				match engine {
					#[cfg(feature = "env_sandbox")]
					Engine::Sandbox => parent.insert(HakoniwaEngine),
					_ => parent.insert(DirectEngine),
				};
				let parent = parent.id();
				let route = world.spawn(ChildOf(parent)).id();
				let home = dir.path().clone();
				world
					.run_async_local_then(async move |world| {
						let route = world.entity(route);
						let process = match is_described {
							false => {
								PtyLauncher::launch(&route, process, size).await
							}
							true => {
								let launch =
									PtyLaunch::describe(&route, &process, size)
										.await
										.unwrap();
								let sent = AtprotoValue::from_serde(&launch)
									.unwrap()
									.to_json_string();
								AtprotoValue::parse_json(&sent)
									.unwrap()
									.into_serde::<PtyLaunch>()
									.unwrap()
									.start(&world)
									.await
							}
						}
						.unwrap();
						let (session, log) = world
							.with(move |world: &mut World| {
								let (session, _) = PtySession::spawn(
									world,
									Caller::Package,
									"bash",
									size,
									PtyLog::DEFAULT_BOUND,
									process,
								);
								let log = world.entity(session).get::<PtyLog>();
								(session, log.unwrap().clone())
							})
							.await;
						let session = world.entity(session);
						let mut reader = log.subscribe(Some(0));
						let write = async |text: String| {
							PtySession::write(&session, Bytes::from(text))
								.await
								.unwrap()
						};
						write(TestShell::QUIET.into()).await;
						until(&mut reader, TestShell::READY).await;
						write(TestShell::run("env | cut -d= -f1 | sort")).await;
						let given = until(&mut reader, TestShell::DONE).await;
						write(TestShell::run("stty size; pwd")).await;
						until(&mut reader, TestShell::DONE)
							.await
							.xpect_contains("21 91")
							.xpect_contains(home.as_str());
						PtySession::resize(
							&session,
							PtySize::new(70, 9).unwrap(),
						)
						.await
						.unwrap();
						write(
						"stty size; sh -c 'echo star''ted; exec sleep 1021'\n"
							.into(),
					)
					.await;
						until(&mut reader, "started\r\n")
							.await
							.xpect_contains("9 70");
						write("\u{3}".into()).await;
						write("echo code $?\n".into()).await;
						until(&mut reader, "code 130").await;
						write(TestShell::run(
							"(trap '' HUP; while :; do date +%s%N > tick; sleep 0.05; done) & true",
						))
						.await;
						until(&mut reader, TestShell::DONE).await;
						let tick = home.join("tick");
						let ticked = async || {
							fs_ext::read_to_string(&tick).unwrap_or_default()
						};
						within(10, async || !ticked().await.is_empty())
							.await
							.xpect_true();
						PtySession::end(&session).await.unwrap();
						let before = ticked().await;
						time_ext::sleep_millis(300).await;
						ticked().await.xpect_eq(before);
						given
					})
					.await
					.xmap(|shell| given.push(shell));
			}
			given[1].xpect_eq(given[0].clone());
		}
	}

	/// A sandbox mapping the operator's subordinate ids runs rootless podman
	/// inside, as root, its state under a share and the network closed.
	#[cfg(all(feature = "env_sandbox", target_os = "linux"))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn runs_podman_inside_a_sandbox() {
		let dir = TempDir::new().unwrap();
		// a root of links into the machine's `/usr`, bound read only, so no
		// image is pulled
		let rootfs = dir.path().join("rootfs");
		fs_ext::create_dir_all(rootfs.join("usr")).unwrap();
		fs_ext::create_dir_all(rootfs.join("etc")).unwrap();
		for (link, target) in [
			("bin", "usr/bin"),
			("sbin", "usr/bin"),
			("lib", "usr/lib"),
			("lib64", "usr/lib"),
		] {
			std::os::unix::fs::symlink(target, rootfs.join(link).as_str())
				.unwrap();
		}
		let state = dir.path();
		let podman = format!(
			"podman --root={state}/root --runroot={state}/runroot --tmpdir={state}/tmp \
			--cgroup-manager=cgroupfs --events-backend=file \
			run --rm --cgroups=disabled --network=none \
			--volume=/usr:/usr:ro --rootfs {rootfs} \
			sh -c 'id -u; echo inside'"
		);
		Engine::Sandbox
			.run(
				Engine::environment(&dir)
					.with_network(Network::Closed)
					.with_ids(UserIds::Subordinate),
				&podman,
			)
			.await
			.unwrap()
			.xpect_eq("0\ninside\n");
	}

	/// A tool missing where provision probes it is installed into the
	/// environment's home, and one its install cannot fix is refused.
	#[beet_core::test]
	async fn provision_installs_a_missing_tool() {
		let dir = TempDir::new().unwrap();
		let installable = Tool::new("marker", ["test", "-f", "marker"])
			.with_install(["touch", "marker"]);
		call_on(
			DirectEngine,
			Engine::environment(&dir),
			Fragment {
				name: "installs".into(),
				tools: vec![installable],
				..default()
			},
			ProvisionEnvironment,
			Request::get("/"),
		)
		.await
		.unwrap();
		fs_ext::exists(dir.path().join("marker"))
			.unwrap()
			.xpect_true();
		call_on(
			DirectEngine,
			Engine::environment(&dir),
			Fragment {
				name: "unfixable".into(),
				tools: vec![
					Tool::new("absent", ["false"]).with_install(["true"]),
				],
				..default()
			},
			ProvisionEnvironment,
			Request::get("/"),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("lacks: tool absent");
	}
}
