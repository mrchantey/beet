use crate::bindings::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Networking mode for the Lightsail instance.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Reflect)]
pub enum LightsailNetworking {
	/// Public static IPv4 address attached to the instance.
	#[default]
	StaticIpv4,
	/// IPv6-only networking (no static IPv4).
	Ipv6,
}

/// Opinionated terraform configuration for a Lightsail instance:
/// - SSH that admits its stack's [`SshAuthority`] alone, and answers with a
///   host certificate it signed
/// - IAM user with a least-privilege inline policy for runtime persistence,
///   and read on exactly the stack secrets its entity's [`ReadsSecrets`] names
/// - Static IP with attachment (configurable via networking mode)
/// - Systemd service that fetches, at every start, the runtime of the release
///   its bootstrap pointer names from the package bucket
/// - A machine bucket of its own holding that pointer and the certificate
///   store, so a rebuilt box serves what the last one did
/// - Optional HTTPS via Caddy reverse proxy with automatic Let's Encrypt
/// - Optional DNS records pointing each authority at the public address,
///   declared as [`DnsRecord`] children
/// - Optional beet ssh on 22, relocating the management sshd
///
/// Authored directly, its records as children:
///
/// ```bsx
/// <LightsailBlock bundle_id="small_3_0" allow_ssh=true exec_route="serve">
/// 	<DnsRecord authority="example.org" proxied=true stage="prod"/>
/// </LightsailBlock>
/// ```
///
/// The box boots http, and the ssh terminal under
/// [`allow_ssh`](Self::allow_ssh), unless its bootstrap names its servers,
/// and binds every declaration remotely.
#[derive(
	Debug, Clone, Get, SetWith, Serialize, Deserialize, Component, Reflect,
)]
#[reflect(Component, Default)]
#[component(immutable, on_insert = ErasedBlock::on_insert::<Self>,
	on_remove = ErasedBlock::on_remove
)]
pub struct LightsailBlock {
	/// Label used as a prefix for all terraform resources, its machine
	/// bucket's among them.
	label: SmolStr,
	/// Tofu variables to be inserted as environment variables
	/// in the lightsail instance. Never a secret: everything the box is told
	/// at boot is readable through the Lightsail api and the tofu state, so a
	/// secret the box needs is a `<SecretBlock/>` it reads from its stack's
	/// store ([`ReadsSecrets`]).
	#[serde(default)]
	env_vars: Vec<Variable>,
	/// DNS records published at the instance's public address: an `A` record
	/// per provider (`AAAA` under [`Ipv6`](LightsailNetworking::Ipv6)
	/// networking). Each authority also lands in the Caddyfile, so declaring
	/// any records turns on HTTPS for them (see [`hosts`](Self::with_host)).
	#[get(skip)]
	#[serde(default)]
	#[set_with(skip)]
	dns: Vec<DnsProvider>,
	/// Serve the beet ssh TUI on port 22: the runtime config gets
	/// `ssh_port=22`, cloud-init moves the box's own sshd to
	/// [`management_ssh_port`](Self::management_ssh_port) before the unit
	/// starts, and the firewall opens both. The unit runs as root (no `User=`
	/// line), so binding 22 needs no extra capability. Note the Lightsail
	/// browser console only dials 22, so management becomes an
	/// [`SshShell`](crate::prelude::SshShell) on the new port.
	#[serde(default)]
	allow_ssh: bool,
	/// Where the management sshd listens once [`allow_ssh`](Self::allow_ssh)
	/// frees port 22 for the TUI.
	management_ssh_port: u16,
	/// The deployed binary's [`BootstrapConfig`], split at render time by
	/// [`BootstrapConfig::split_channels`]: boot selection (the store, the
	/// `--server` set) rides the systemd `ExecStart` invocation, ambient service
	/// config rides the unit's `Environment=` lines. The platform bindings the
	/// block owns (the bind host, the runtime's port, the deploy identity) are
	/// merged in at render time.
	#[serde(default)]
	bootstrap: BootstrapConfig,
	/// Hostnames Caddy serves over HTTPS, with automatic Let's Encrypt
	/// certificates, that this block publishes no record for: its
	/// [`CaddyHost`] children the stage names, served ahead of the
	/// [`dns`](Self::with_dns) authorities. With neither, the runtime's own
	/// port is opened for plain HTTP.
	#[get(skip)]
	#[serde(default)]
	#[set_with(skip)]
	hosts: Vec<SmolStr>,
	/// AWS availability zone. Defaults to the stack's region with suffix 'a', ie `us-west-2a`.
	#[set_with(unwrap_option, into)]
	availability_zone: Option<SmolStr>,
	/// Lightsail blueprint ID, defaults to `amazon_linux_2023`.
	blueprint_id: SmolStr,
	/// Lightsail bundle ID (instance size), defaults to `nano_3_0`.
	#[set_with(into)]
	bundle_id: SmolStr,
	/// Networking mode, defaults to static IPv4.
	networking: LightsailNetworking,
	/// Explicit port the runtime's server listens on. When `None`, resolved
	/// from `--port` / `BEET_PORT` or
	/// [`DEFAULT_HTTP_PORT`](beet_net::prelude::DEFAULT_HTTP_PORT) via
	/// [`runtime_port`](Self::runtime_port). Until infra declaration is wired
	/// to the served site's state (like SST), this must match the markup
	/// `HttpServer{port}`.
	#[get(skip)]
	#[set_with(unwrap_option)]
	runtime_port: Option<u16>,
	/// The positional route the unit dispatches on boot, appended after the
	/// argv channel: `exec /opt/<stack-name>/app --package=.. --server=..
	/// serve`.
	///
	/// An entry whose root is a `CliServer` dispatcher selects its command with
	/// a positional arg, so a deployed site says which of its routes *is* the
	/// site. Distinct from [`BootstrapConfig::path`], which is the opening page
	/// of a tui/ssh surface once booted, not a boot selector.
	#[set_with(unwrap_option, into)]
	exec_route: Option<SmolStr>,
	/// The runtime the box runs, the entry's `linux-x64` one when absent.
	#[set_with(unwrap_option, into)]
	runtime: Option<RuntimeName>,
}

impl Default for LightsailBlock {
	fn default() -> Self {
		Self {
			label: "main-lightsail".into(),
			hosts: Vec::new(),
			availability_zone: None,
			blueprint_id: "amazon_linux_2023".into(),
			bundle_id: "nano_3_0".into(),
			networking: LightsailNetworking::default(),
			env_vars: Vec::new(),
			dns: Vec::new(),
			allow_ssh: false,
			management_ssh_port: 2222,
			bootstrap: default(),
			runtime_port: None,
			exec_route: None,
			runtime: None,
		}
	}
}

/// A hostname a box's Caddy serves that the box publishes no record for,
/// declared as a child of the [`LightsailBlock`]: a host another compute
/// answers at this stage, kept while a rollback may move its record back,
/// since a change to the Caddyfile's names changes the box's `user_data`
/// and so replaces it. A host naming a [`stage`](Self::stage) is served at
/// that stage alone, as a [`DnsRecord`] is published.
///
/// ```bsx
/// <LightsailBlock allow_ssh=true>
/// 	<CaddyHost authority="example.org" stage="prod"/>
/// 	<DnsRecord authority="app.example.org" stage="prod"/>
/// </LightsailBlock>
/// ```
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub struct CaddyHost {
	/// Fully-qualified hostname, eg `example.org`.
	pub authority: SmolStr,
	/// The one stage that serves this host, every stage when absent.
	pub stage: Option<StageName>,
}

/// What a [`LightsailBlock`]'s stage serves beneath it: the [`DnsRecord`]
/// children it publishes and the [`CaddyHost`] children it serves without
/// one.
#[derive(SystemParam)]
pub struct LightsailHosts<'w, 's> {
	records: DnsRecords<'w, 's>,
	stacks: StackQuery<'w, 's>,
	children: Query<'w, 's, &'static Children>,
	hosts: Query<'w, 's, &'static CaddyHost>,
}

impl LightsailHosts<'_, '_> {
	/// The [`CaddyHost`] authorities beneath `block` its stack's stage
	/// serves, in declaration order.
	pub fn served(&self, block: Entity) -> Vec<SmolStr> {
		let stack = self.stacks.resolve(block);
		self.children
			.get(block)
			.into_iter()
			.flatten()
			.filter_map(|child| self.hosts.get(*child).ok())
			.filter(|host| {
				host.stage
					.as_ref()
					.is_none_or(|stage| stage == stack.stage())
			})
			.map(|host| host.authority.clone())
			.collect()
	}
}

impl LightsailBlock {
	/// The Caddy release installed as the TLS terminator, pinned so a box built
	/// today and a box built next month are the same box. Bump deliberately.
	pub const CADDY_VERSION: &'static str = "2.11.4";

	/// The managed policy the box's runtime user is attached to, rendered
	/// untyped since no binding is generated for it.
	const RUNTIME_POLICY_TYPE: &'static str = "aws_iam_policy";

	/// How many CONSECUTIVE passes the release gate needs before it calls a box
	/// served.
	///
	/// One pass is luck. The gate's checks are cheap and a crash-looping or
	/// half-built runtime answers some of them some of the time: prod's own first
	/// ten seconds after a deploy have alternated `200` and `500` on the very
	/// route the gate polls, which a single lucky poll reports as success. Three
	/// in a row spans two poll intervals, so it costs ten seconds on a healthy
	/// box and catches that shape.
	pub const RELEASE_STREAK: u32 = 3;

	/// The prefix in the box's machine bucket Caddy's certificate store is
	/// saved under, beside the release pointer.
	///
	/// A certificate is the one thing a rebuilt box cannot make for itself:
	/// issuance is a public CA's rate-limited validation through the firewall
	/// terraform is still applying, and it fails outright while the CA is down,
	/// which is how a rebuild took the site out for hours. So the store
	/// outlives the box: a timer saves it, cloud-init restores it before Caddy
	/// starts, and a rebuilt box serves on the certificate the last one held
	/// (good for 90 days, renewed by Caddy a month early as usual). Only the
	/// first box of a stage ever issues at boot.
	pub const CADDY_STORE_PREFIX: &'static str = "caddy";

	/// The bootstrap pointer's key in the machine bucket: an env file naming
	/// the release the box runs and its runtime's blob, read by the unit at
	/// every start before any beet code runs ([`release_pointer`]).
	///
	/// [`release_pointer`]: Self::release_pointer
	pub const RELEASE_POINTER: &'static str = "release.env";

	/// The shared credentials file the box's identity is written into at
	/// boot, and a package store's profile beside it by the fetch script.
	pub const CREDENTIALS_FILE: &'static str = "/root/.aws/credentials";

	/// The pointer's variable naming the runtime's blob in the package
	/// bucket, the file the unit downloads and runs.
	pub const RUNTIME_KEY_VAR: &'static str = "BEET_RUNTIME_KEY";

	/// The box's machine bucket, ie `beet-site--prod--main-lightsail-machine`:
	/// what the box needs before beet runs and keeps across a rebuild, its
	/// bootstrap pointer and its certificate store, apart from the package
	/// bucket, which holds the published records and nothing else.
	pub fn machine_bucket(&self, stack: &ResolvedStack) -> String {
		stack.resource_name(self.build_label("machine")).to_string()
	}

	/// The bootstrap pointer for `served`: the release this box runs, its
	/// package uri and the cid it must hash to, as the launch parses them
	/// ([`BootstrapConfig::to_env`]), and [`RUNTIME_KEY_VAR`] naming its
	/// runtime's blob, an env file one shell `.` and one systemd
	/// `EnvironmentFile=` both read.
	///
	/// [`RUNTIME_KEY_VAR`]: Self::RUNTIME_KEY_VAR
	///
	/// ## Errors
	/// Errors when the release ships no runtime for this box.
	pub fn release_pointer(&self, served: &ServedRelease) -> Result<String> {
		let (_, blob) =
			served.runtime(Platform::LinuxX64, self.runtime.as_ref())?;
		served
			.bootstrap()
			.to_env()
			.into_iter()
			.chain([(
				SmolStr::from(Self::RUNTIME_KEY_VAR),
				SmolStr::from(ServedRelease::blob_key(&blob).as_str()),
			)])
			.map(|(key, value)| {
				Self::env_value(&value).map(|value| format!("{key}={value}\n"))
			})
			.collect::<Result<String>>()
	}

	/// `value` as both a shell `.` and a systemd `EnvironmentFile=` read it:
	/// bare when every character is inert to both, else single quoted, so a
	/// store uri's `&` never backgrounds the assignment it ends. A value
	/// holding a `'` is refused, which no single quoting carries for both.
	fn env_value(value: &str) -> Result<String> {
		let inert = |char: char| {
			char.is_ascii_alphanumeric() || "-_./:@+,%".contains(char)
		};
		match value {
			value if value.chars().all(inert) => value.to_string().xok(),
			value if value.contains('\'') => bevybail!(
				"the release pointer cannot carry `{value}`: a `'` has no \
				quoting a shell and systemd both read"
			),
			value => format!("'{value}'").xok(),
		}
	}


	/// Build a prefixed label for terraform resources.
	pub fn build_label(&self, suffix: &str) -> String {
		format!("{}--{}", self.label, suffix)
	}

	/// The port the box's own sshd answers on: the
	/// [`management_ssh_port`](Self::management_ssh_port) once
	/// [`allow_ssh`](Self::allow_ssh) gives 22 to the runtime, else 22.
	pub fn sshd_port(&self) -> u16 {
		match self.allow_ssh {
			true => self.management_ssh_port,
			false => 22,
		}
	}

	/// The box's ssh identity under its stack's [`SshAuthority`]: certified
	/// as its stack-composed name, ie `beet-site--prod--site`, signed into as
	/// the blueprint's user on its [`sshd_port`](Self::sshd_port).
	pub fn ssh_host(&self, stack: &ResolvedStack) -> SshHost {
		SshHost::new(
			self.label.clone(),
			stack.resource_name(self.label.clone()),
			self.ssh_user(),
			Self::ADDRESS_OUTPUT,
		)
		.with_port(self.sshd_port())
	}

	/// The tofu output holding the box's public address.
	pub const ADDRESS_OUTPUT: &'static str = "public_address";

	/// Resolve the SSH user based on the blueprint.
	/// Amazon Linux uses `ec2-user`, Ubuntu uses `ubuntu`.
	pub fn ssh_user(&self) -> &str {
		if self.blueprint_id.contains("ubuntu") {
			"ubuntu"
		} else {
			"ec2-user"
		}
	}

	/// Add a DNS record published at the instance's public address
	/// (repeatable, see [`dns`](Self::dns)).
	pub fn with_dns(mut self, dns: DnsProvider) -> Self {
		self.dns.push(dns);
		self
	}

	/// Serve `host` through Caddy with no record published for it (repeatable,
	/// see [`hosts`](Self::hosts)).
	pub fn with_host(mut self, host: impl Into<SmolStr>) -> Self {
		self.hosts.push(host.into());
		self
	}

	/// This block as its stage publishes it: its own records, then the
	/// [`DnsRecord`] children of `entity` the stage names, and the
	/// [`CaddyHost`] children it names.
	pub fn published(
		&self,
		hosts: &LightsailHosts,
		entity: Entity,
	) -> Result<Self> {
		let block = hosts
			.served(entity)
			.into_iter()
			.fold(self.clone(), Self::with_host);
		hosts
			.records
			.of(entity)?
			.into_iter()
			.fold(block, Self::with_dns)
			.xok()
	}

	/// Every hostname Caddy serves, each [`host`](Self::with_host) and
	/// [`dns`](Self::with_dns) authority, sorted and unique so a host moving
	/// between the two leaves the Caddyfile, and with it the box, as it was.
	/// Non-empty means Caddy terminates TLS on 80/443 and the runtime's port
	/// stays private.
	fn caddy_hostnames(&self) -> Vec<&SmolStr> {
		let mut hostnames = self
			.hosts
			.iter()
			.chain(self.dns.iter().map(|dns| dns.authority()))
			.collect::<Vec<_>>();
		hostnames.sort();
		hostnames.dedup();
		hostnames
	}

	/// The Caddyfile: one site block serving every hostname.
	fn caddyfile(&self) -> String {
		let hostnames = self
			.caddy_hostnames()
			.iter()
			.map(|hostname| hostname.as_str())
			.collect::<Vec<_>>()
			.join(", ");
		format!(
			"{hostnames} {{
    reverse_proxy localhost:{}
}}",
			self.runtime_port()
		)
	}

	/// Publish each [`dns`](Self::with_dns) record at `address_ref`, a terra
	/// field-ref resolving to the instance's public IP.
	fn emit_dns(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		address_ref: &str,
		ipv6: bool,
	) -> Result {
		for dns in &self.dns {
			let suffix = dns.authority().replace('.', "-");
			dns.emit_address(
				stack,
				config,
				&self.build_label(&format!("dns-{suffix}")),
				address_ref,
				ipv6,
			)?;
		}
		Ok(())
	}

	/// The inline IAM policy document for the box's runtime identity, LOWERED
	/// from the [`AccessGrants`] the stack's blocks declared by the shared
	/// [`IamPolicy`]. The grants this block owns internally are added here
	/// because its declaration may grant nothing: the package bucket it pulls
	/// its runtime from at boot, its machine bucket (read, for its bootstrap
	/// pointer and its saved certificate store, and with hostnames write on
	/// the certificate store's prefix alone, so a compromised box still cannot
	/// move its own release), its own log group, and read on exactly the
	/// `secrets` it fetches: the ones its [`ReadsSecrets`] names and its ssh
	/// host key and certificate.
	fn runtime_policy(
		&self,
		stack: &ResolvedStack,
		package: &PackageBucket,
		access: &AccessGrants,
		secrets: &[SecretRef],
	) -> Result<String> {
		let region = stack.aws_region()?;
		let log_group = self.log_group(stack);
		let machine_bucket = self.machine_bucket(stack);
		let certificate_store = value!({
			"Sid": "CertificateStore",
			"Effect": "Allow",
			"Action": ["s3:PutObject"],
			"Resource": format!(
				"arn:aws:s3:::{machine_bucket}/{}/*",
				Self::CADDY_STORE_PREFIX
			)
		});
		IamPolicy::new(region.clone(), "lightsail instance")
			// seeded, since a bare `StoreUriBlock` package store declares no
			// grant; an R2 bucket answers to its parked pair instead, whose
			// parameters its block grants
			.xmap(|policy| match package.is_aws() {
				true => policy.read_bucket(package.name.as_str()),
				false => policy,
			})
			.read_bucket(&machine_bucket)
			.lower(access)?
			.xmap(|policy| match self.caddy_hostnames().is_empty() {
				true => policy,
				false => policy.statement(certificate_store),
			})
			// the block's own log group, for the CloudWatch agent
			.statement(value!({
				"Sid": "OwnLogGroup",
				"Effect": "Allow",
				"Action": [
					"logs:CreateLogGroup",
					"logs:CreateLogStream",
					"logs:PutLogEvents",
					"logs:DescribeLogStreams"
				],
				"Resource": [
					format!("arn:aws:logs:{region}:*:log-group:{log_group}"),
					format!("arn:aws:logs:{region}:*:log-group:{log_group}:*")
				]
			}))
			.read_secrets(stack, secrets)
			.render()
	}

	/// The port the runtime's server listens on: the block's explicit
	/// [`runtime_port`](Self::with_runtime_port) if set, else `--port` /
	/// `BEET_PORT`, else
	/// [`DEFAULT_HTTP_PORT`](beet_net::prelude::DEFAULT_HTTP_PORT) (8337). Must
	/// match the served site's markup port. With a hostname Caddy reverse-proxies
	/// 443 -> this port; without one the instance opens this port publicly.
	pub fn runtime_port(&self) -> u16 {
		beet_net::prelude::resolve_server_port(self.runtime_port)
	}

	/// The memory guards for this box: a swapfile, a ceiling on the runtime's
	/// own unit, and a per-minute sampler naming the release each reading belongs to.
	fn memory_guards(&self, stack: &ResolvedStack) -> MemoryGuards {
		let service = Self::service_name(stack);
		MemoryGuards::for_ram_mb(service.clone(), self.bundle_ram_mb())
			.with_release_env(format!("/etc/{service}/release.env"))
	}

	/// The USABLE memory of this block's bundle, in MiB: what the instance
	/// reports, not what the bundle advertises. A `small_3_0` is sold as 2 GB
	/// and boots with 1913 MB, and a ceiling sized against the larger figure is
	/// a ceiling above what the box has.
	fn bundle_ram_mb(&self) -> u64 {
		match self.bundle_id.split('_').next().unwrap_or_default() {
			"nano" => 512,
			"micro" => 961,
			"small" => 1913,
			"medium" => 3837,
			"large" => 7937,
			// an unknown bundle is sized as the smallest, so a guess is never
			// a ceiling above the box
			_ => 512,
		}
	}

	/// The CloudWatch log group the instance forwards its runtime's logs to, the
	/// single source of truth shared by the cloud-init agent config and
	/// `WatchTarget::Instance`. Includes the label so distinct blocks in one
	/// stack do not collide.
	pub fn log_group(&self, stack: &ResolvedStack) -> String {
		format!("/{}/{}/{}", stack.name(), self.label, stack.stage())
	}

	/// The systemd unit, and the name every path on the box is built from.
	fn service_name(stack: &ResolvedStack) -> &StackName { stack.name() }

	/// Build the user data script that provisions the instance: the Caddy
	/// install, the sshd relocation, the CloudWatch agent, the systemd unit
	/// that runs the runtime, and the removal of the preinstalled SSM agent.
	///
	/// ## The rebuild rule
	///
	/// **Everything rendered here is MACHINE config, and any change to it
	/// replaces the instance.** Terraform has no way to update `user_data` in
	/// place, so an edit to this script is a new box: a cold page cache, a
	/// burst-credit balance reset to zero, an outage window and a fresh Let's
	/// Encrypt issuance. That is the right answer for a change to what the box
	/// *is* (a new Caddy, a new blueprint, a new unit definition) and the wrong
	/// answer for a change to what it *runs*.
	///
	/// So RUNTIME config is deliberately absent. The release the box runs and its
	/// runtime's blob live in its machine bucket's bootstrap pointer
	/// ([`RELEASE_POINTER`](Self::RELEASE_POINTER)), and the unit resolves them
	/// at every start through the fetch/run script pair below. A code-only
	/// deploy therefore renders a byte-identical script, terraform plans no
	/// change to the instance, and [`LightsailRelease`] rewrites the pointer and
	/// rolls the running unit onto the new release instead. Pinned by
	/// `code_only_deploy_renders_one_box`.
	///
	/// Adding a value here is a decision to rebuild the box whenever that value
	/// changes. If it changes per deploy it belongs on the release pointer, not
	/// in this script.
	///
	/// ## Surviving a spike
	///
	/// The box is 1913 MB with no swap, so there is no headroom and no graceful
	/// degradation: the kernel's only move under pressure is to kill the largest
	/// process, which is always the runtime, and on 2026-09-30 it did. Three pieces
	/// answer that, all machine config and so all costing a rebuild:
	///
	/// - a **swapfile**, so a spike degrades into slowness rather than a kill;
	/// - **`MemoryHigh` / `MemoryMax` / `MemorySwapMax`** on the unit, so an
	///   overrun reclaims, then spills into a bounded slice of the swapfile, and
	///   finally takes THIS unit alone (restarted in `RestartSec`) rather than
	///   the kernel choosing a victim and possibly taking Caddy or the
	///   management ssh daemon with it. The ceiling sits well above the runtime's
	///   honest peak (~560 MB under
	///   [`ServerLimits`](beet_net::prelude::ServerLimits)) and well below the
	///   box's total, so it bites only on a real fault, and the swap slice is
	///   bounded so a runaway dies in seconds instead of thrashing indefinitely;
	/// - the **per-minute sampler** of [`memory_script`](Self::memory_script),
	///   so the next occurrence is a curve rather than a single number printed by
	///   the kernel as it kills.
	///
	/// `refs` are the terraform interpolation expressions the script carries
	/// (ie `${aws_iam_access_key.xxx.id}`), resolved by terraform before the
	/// script runs on the instance.
	fn build_user_data(
		&self,
		stack: &ResolvedStack,
		package: &PackageBucket,
		refs: &MachineRefs,
	) -> Result<SmolStr> {
		let service = Self::service_name(stack);
		let region = stack.aws_region()?;
		let port = self.runtime_port();
		let caddy_store_prefix = Self::CADDY_STORE_PREFIX;
		let machine_bucket = self.machine_bucket(stack);
		// the deployed binary's config, with the platform bindings this block owns
		// merged in, then split onto its two channels. The deploy identity is
		// absent by design: it is per-deploy, so it rides the release pointer.
		let runtime = BootstrapConfig {
			host: Some(core::net::Ipv4Addr::UNSPECIFIED.into()),
			port: Some(port),
			ssh_port: self.allow_ssh.then_some(22),
			// the deployed stage, so the running process reports (and names cloud
			// resources for) the stage it is actually deployed to.
			stage: stack.stage().clone(),
			// a deployed box IS remote: without it a declared
			// `<DynamoTableBlock/>` resolves to a directory on the box
			service_access: ServiceAccess::Remote,
			..deployed_servers(&self.bootstrap, self.allow_ssh)
		};
		let (argv, env) = runtime.split_channels();
		// boot selection rides the `ExecStart` invocation. `to_argv` validates every
		// token against a shell-safe charset, so an arg that would corrupt the unit
		// file is a render error rather than a silently broken deploy.
		let exec_args = argv
			.to_argv()?
			.iter()
			.map(|arg| format!(" {arg}"))
			.collect::<String>()
			// the boot route is positional, so it trails every flag.
			.xmap(|args| match &self.exec_route {
				Some(route) => format!("{args} {route}"),
				None => args,
			});
		// ambient service config rides `Environment=` lines, named by the same
		// table the runtime parses.
		let bootstrap_env = env
			.to_env()
			.iter()
			.map(|(key, value)| format!("Environment={key}={value}\n"))
			.collect::<String>()
			// the file a profile the package store signs as is read from, named
			// rather than left to a home directory a unit may not set
			.xmap(|env| match package.profile.is_some() {
				true => format!(
					"{env}Environment=AWS_SHARED_CREDENTIALS_FILE={}\n",
					Self::CREDENTIALS_FILE
				),
				false => env,
			});
		// free port 22 for the TUI: comment out any explicit `Port` in the main
		// sshd config and declare the management port in a drop-in, ordered
		// before the unit starts so 22 is unbound when the runtime claims it
		let ssh_setup = if self.allow_ssh {
			let management_ssh_port = self.management_ssh_port;
			format!(
				r#"
# move the management sshd off 22 so the app can serve ssh there
sed -i 's/^Port /#Port /' /etc/ssh/sshd_config
mkdir -p /etc/ssh/sshd_config.d
echo 'Port {management_ssh_port}' > /etc/ssh/sshd_config.d/90-beet-management.conf
systemctl restart sshd
"#
			)
		} else {
			String::new()
		};

		// build optional HTTPS setup via Caddy, serving every hostname (the
		// hosts + the dns authorities)
		let https_setup = if self.caddy_hostnames().is_empty() {
			String::new()
		} else {
			let caddyfile = self.caddyfile();
			let caddy_version = Self::CADDY_VERSION;
			// the upstream static binary, not a distro package: Caddy publishes no
			// `amzn` rpms, and its repo-setup script still writes an `amzn/2023`
			// baseurl with `skip_if_unavailable=1`, so `dnf install -y caddy`
			// no-opped and the box booted with no TLS terminator at all.
			format!(
				r#"
# install Caddy for HTTPS reverse proxy with automatic Let's Encrypt
curl -sSLf 'https://github.com/caddyserver/caddy/releases/download/v{caddy_version}/caddy_{caddy_version}_linux_amd64.tar.gz' \
  | tar -xz -C /usr/local/bin caddy
chmod +x /usr/local/bin/caddy
# fail the boot loudly rather than serve nothing on 443
/usr/local/bin/caddy version || exit 1

id caddy >/dev/null 2>&1 || useradd --system --home /var/lib/caddy --create-home --shell /usr/sbin/nologin caddy
mkdir -p /etc/caddy /var/lib/caddy
chown -R caddy:caddy /var/lib/caddy

cat > /etc/caddy/Caddyfile <<'CADDY_EOF'
{caddyfile}
CADDY_EOF

# the certificate store outlives the box (see `CADDY_STORE_PREFIX`): restore
# what the last box saved so this one serves without an issuance
aws s3 sync --no-progress "s3://{machine_bucket}/{caddy_store_prefix}/" /var/lib/caddy/ >&2 \
  || echo "beet: no saved certificate store, caddy will obtain one" >&2
chown -R caddy:caddy /var/lib/caddy

cat > /etc/systemd/system/caddy-backup.service <<'CADDY_BACKUP_EOF'
[Unit]
Description=Save Caddy's certificate store to the package bucket
After=caddy.service

[Service]
Type=oneshot
ExecStart=/usr/bin/aws s3 sync --no-progress /var/lib/caddy/ s3://{machine_bucket}/{caddy_store_prefix}/
CADDY_BACKUP_EOF

cat > /etc/systemd/system/caddy-backup.timer <<'CADDY_TIMER_EOF'
[Unit]
Description=Save Caddy's certificate store every 15 minutes

[Timer]
OnBootSec=2min
OnUnitActiveSec=15min

[Install]
WantedBy=timers.target
CADDY_TIMER_EOF
cat > /etc/systemd/system/caddy.service <<'CADDY_UNIT_EOF'
[Unit]
Description=Caddy
After=network-online.target
Requires=network-online.target

[Service]
Type=notify
User=caddy
Group=caddy
ExecStart=/usr/local/bin/caddy run --environ --config /etc/caddy/Caddyfile
ExecReload=/usr/local/bin/caddy reload --config /etc/caddy/Caddyfile --force
TimeoutStopSec=5s
LimitNOFILE=1048576
PrivateTmp=true
ProtectSystem=full
AmbientCapabilities=CAP_NET_BIND_SERVICE

[Install]
WantedBy=multi-user.target
CADDY_UNIT_EOF

systemctl daemon-reload
systemctl enable --now caddy-backup.timer
# enabled, not started: `<LightsailRelease/>` starts it once the apply has
# opened the firewall. Started here it raced the ports resource on a rebuilt
# box, and every ACME attempt against a closed 80 burned Let's Encrypt's
# validation budget when it was scarcest
systemctl enable caddy
"#
			)
		};

		// Survive a spike instead of being killed by one, and leave a reading
		// behind either way; see [`MemoryGuards`] for all three pieces and why
		// every one of them is best-effort. Machine config, so it rides this
		// script and a change to it replaces the box (see the rebuild rule).
		let guards = self.memory_guards(stack);
		let memory_setup = guards.setup_script();
		let memory_unit_lines = guards.unit_lines();

		// build CloudWatch agent setup for log forwarding; the log group matches
		// `AwsWatch::for_lightsail` so `watch` tails the same group.
		//
		// `timestamp_format` is what makes the forwarded event carry the time the
		// line was WRITTEN rather than the time the agent happened to ingest it,
		// so a stall is correlatable against CloudWatch metrics. `timezone` is
		// required alongside it: the agent interprets a parsed stamp as LOCAL by
		// default and beet emits `Z`. `multi_line_start_pattern` reuses that same
		// regex so a panic backtrace stays one event instead of N.
		//
		// No `retention_in_days`: the stack's log group owns retention, and an
		// agent told to manage it calls `logs:DescribeLogGroups`, which the box's
		// identity is never granted.
		let log_group = self.log_group(stack);
		let (mem_log, mem_stream) = (guards.log_path(), guards.log_stream());
		let cloudwatch_setup = format!(
			r#"
# install and configure CloudWatch agent for log forwarding
dnf install -y amazon-cloudwatch-agent
cat > /opt/aws/amazon-cloudwatch-agent/etc/common-config.toml <<'CCEOF'
[credentials]
shared_credential_profile = "default"
shared_credential_file = "/root/.aws/credentials"
CCEOF
cat > /opt/aws/amazon-cloudwatch-agent/etc/amazon-cloudwatch-agent.json <<'CWEOF'
{{
  "agent": {{
    "run_as_user": "root",
    "region": "{region}"
  }},
  "logs": {{
    "logs_collected": {{
      "files": {{
        "collect_list": [
          {{
            "file_path": "/var/log/{service}.log",
            "log_group_name": "{log_group}",
            "log_stream_name": "{service}",
            "timestamp_format": "%Y-%m-%dT%H:%M:%S.%fZ",
            "timezone": "UTC",
            "multi_line_start_pattern": "{{timestamp_format}}"
          }},
          {{
            "file_path": "{mem_log}",
            "log_group_name": "{log_group}",
            "log_stream_name": "{mem_stream}",
            "timestamp_format": "%Y-%m-%dT%H:%M:%S.%fZ",
            "timezone": "UTC"
          }}
        ]
      }}
    }}
  }}
}}
CWEOF
/opt/aws/amazon-cloudwatch-agent/bin/amazon-cloudwatch-agent-ctl -a fetch-config -m onPremise -s -c file:/opt/aws/amazon-cloudwatch-agent/etc/amazon-cloudwatch-agent.json
"#
		);

		// Amazon's preinstalled SSM agent serves Session Manager and Run Command,
		// neither of which beet uses: the box is managed over the relocated sshd,
		// and the secret store reaches Parameter Store through the API, never the
		// agent. Left running, every call it makes is denied (~100 `AccessDenied`
		// a day in the journal), so remove it. Best-effort, and a no-op on an
		// image that lacks it. Its first registration attempt still lands, four
		// `AccessDenied` lines at first boot: Lightsail prepends its own shell
		// script to `user_data`, so this runs in `cloud-final`, while the agent
		// starts at `network-online.target`, before any user script can.
		let ssm_removal = r#"
# remove the preinstalled SSM agent: nothing here uses it, and every call it
# makes is denied
if rpm -q amazon-ssm-agent >/dev/null 2>&1; then
  systemctl disable --now amazon-ssm-agent || true
  dnf remove -y amazon-ssm-agent || echo "beet: could not remove amazon-ssm-agent" >&2
fi
"#;

		// the box's sshd trusts the stack's authority, read with the
		// credentials written just before it
		let ssh_trust = self.ssh_host(stack).trust_stanza(stack)?;

		// the two release scripts, the whole of the machine's knowledge about
		// finding its binary. Neither names a version.
		let fetch_script = self.fetch_script(stack, package)?;
		let run_script = self.run_script(stack, &exec_args);

		// uses __PLACEHOLDER__ tokens for terraform refs that contain ${}
		// which would conflict with Rust's format! macro
		let script = format!(
			r#"#!/bin/bash
set -euo pipefail

# configure AWS credentials for binary download and runtime S3 access
mkdir -p /root/.aws
cat > /root/.aws/credentials <<CREDS
[default]
aws_access_key_id = __ACCESS_KEY_ID__
aws_secret_access_key = __ACCESS_KEY_SECRET__
CREDS
cat > /root/.aws/config <<CONF
[default]
region = {region}
CONF
{ssh_trust}
mkdir -p /opt/{service} /etc/{service}

# install the release scripts: the unit resolves the current binary at every
# start, so this box is described without naming a deploy
cat > /usr/local/bin/{service}-fetch <<'FETCH_EOF'
{fetch_script}
FETCH_EOF
cat > /usr/local/bin/{service}-run <<'RUN_EOF'
{run_script}
RUN_EOF
chmod +x /usr/local/bin/{service}-fetch /usr/local/bin/{service}-run
{ssh_setup}{memory_setup}
# The runtime credentials live in a 0600 file, NOT in the unit: a unit is
# world-readable by convention and `systemctl cat` hands it to any local user.
# `install -m 600 /dev/null` creates the file private before a byte of it
# exists, and the redirect below keeps that mode.
install -m 600 /dev/null /etc/{service}.env
cat > /etc/{service}.env <<'ENVEOF'
AWS_ACCESS_KEY_ID=__ACCESS_KEY_ID__
AWS_SECRET_ACCESS_KEY=__ACCESS_KEY_SECRET__
ENVEOF
chmod 600 /etc/{service}.env
# create systemd service; the credentials arrive through EnvironmentFile
cat > /etc/systemd/system/{service}.service <<'EOF'
[Unit]
Description={service}
After=network.target
[Service]
Type=simple
ExecStart=/usr/local/bin/{service}-run
WorkingDirectory=/opt/{service}
Restart=always
RestartSec=3
{memory_unit_lines}StandardOutput=append:/var/log/{service}.log
StandardError=append:/var/log/{service}.log
Environment=RUST_LOG=info
Environment=AWS_REGION={region}
EnvironmentFile=/etc/{service}.env
{bootstrap_env}__ENV_VARS__[Install]
WantedBy=multi-user.target
EOF
systemctl daemon-reload
systemctl enable --now {service}.service
{https_setup}{cloudwatch_setup}{ssm_removal}"#
		);

		// build env var lines for terraform variable references
		let env_var_lines: String = self
			.env_vars
			.iter()
			.map(|variable| {
				format!(
					"Environment={}=__VAR_{}__\n",
					variable.key(),
					variable.key()
				)
			})
			.collect();

		// The rendered script is a terraform string, so terraform reads every
		// `${..}` in it as an interpolation. The shell's own parameter
		// expansions (`${BEET_ARTIFACT_KEY:-}`) are not terraform expressions,
		// and one of them is a parse error rather than a mis-render: the colon
		// in `:-` is not valid in an interpolation, so `tofu validate` rejects
		// the whole config. Escape every literal one to `$${..}` BEFORE the
		// placeholders below become real terraform refs, which is exactly why
		// those are placeholders.
		let script = script.replace("${", "$${");

		// replace placeholder tokens with terraform interpolation expressions
		let mut script = script
			.replace("__ACCESS_KEY_ID__", &refs.access_key_id)
			.replace("__ACCESS_KEY_SECRET__", &refs.access_key_secret)
			.replace("__ENV_VARS__", &env_var_lines);

		// replace env_var placeholders with terraform variable references
		for variable in &self.env_vars {
			script = script.replace(
				&format!("__VAR_{}__", variable.key()),
				&variable.tf_var_ref(),
			);
		}

		SshAuthority::interpolate(&script).xmap(SmolStr::from).xok()
	}

	/// The release fetcher installed at `/usr/local/bin/<stack-name>-fetch`:
	/// read the machine bucket's bootstrap pointer, install the runtime blob it
	/// names from the package bucket, and the release identity it carries.
	///
	/// A fetch failure is not fatal while a binary is already installed. A
	/// restart after a crash must not be blocked by a transient S3 error, and
	/// the box keeps serving what it has rather than serving nothing.
	fn fetch_script(
		&self,
		stack: &ResolvedStack,
		package: &PackageBucket,
	) -> Result<String> {
		Self::render_script(
			r#"#!/bin/bash
# Install the release the machine bucket's pointer names.
set -uo pipefail
mkdir -p /opt/__APP__ /etc/__APP__
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
__PACKAGE_CREDENTIALS__
if ! aws s3 cp --no-progress "s3://__MACHINE__/__POINTER__" "$tmp/release.env" >&2; then
	echo "beet: no release pointer at s3://__MACHINE__/__POINTER__, keeping the installed binary" >&2
elif ! . "$tmp/release.env"; then
	echo "beet: release pointer is unreadable, keeping the installed binary" >&2
elif [ -z "${__RUNTIME_KEY_VAR__:-}" ]; then
	# guarded: under `set -u` a bare expansion of a missing var would abort the
	# whole script instead of landing here
	echo "beet: release pointer names no __RUNTIME_KEY_VAR__, keeping the installed binary" >&2
elif ! aws s3 cp --no-progress __PACKAGE_ARGS__"s3://__BUCKET__/$__RUNTIME_KEY_VAR__" "$tmp/app" >&2; then
	echo "beet: cannot download $__RUNTIME_KEY_VAR__, keeping the installed binary" >&2
else
	# staged in the destination directory then renamed, so the swap is atomic
	# and never truncates an inode something is still executing
	install -m 755 "$tmp/app" /opt/__APP__/app.next
	install -m 644 "$tmp/release.env" /etc/__APP__/release.env.next
	mv -f /opt/__APP__/app.next /opt/__APP__/app
	mv -f /etc/__APP__/release.env.next /etc/__APP__/release.env
	echo "beet: installed release ${BEET_PACKAGE_CID:-unknown}" >&2
fi

if [ ! -x /opt/__APP__/app ]; then
	echo "beet: no binary installed and none could be fetched" >&2
	exit 1
fi
touch /etc/__APP__/release.env
"#,
			stack,
			&[
				("__PACKAGE_CREDENTIALS__", package.credentials.as_deref().unwrap_or_default()),
				("__PACKAGE_ARGS__", &package.cp_args()),
				("__BUCKET__", &package.name),
				("__MACHINE__", &self.machine_bucket(stack)),
				("__POINTER__", Self::RELEASE_POINTER),
				("__RUNTIME_KEY_VAR__", Self::RUNTIME_KEY_VAR),
			],
		)
		.xok()
	}

	/// The unit's `ExecStart`, at `/usr/local/bin/<stack-name>-run`: install
	/// the current release, load the deploy identity it published, exec it.
	///
	/// Resolving the release per start (rather than at provision time) is the
	/// whole trick: `systemctl restart` is a deploy, and the machine config
	/// stays constant across every one of them. The `exec` keeps the unit's
	/// `MainPID` on the runtime itself, so a caller can read the running process's
	/// own environment to prove which release is serving.
	fn run_script(&self, stack: &ResolvedStack, exec_args: &str) -> String {
		Self::render_script(
			r#"#!/bin/bash
# Launch the current release.
set -euo pipefail
/usr/local/bin/__APP__-fetch
set -a
. /etc/__APP__/release.env
set +a
exec /opt/__APP__/app__EXEC_ARGS__
"#,
			stack,
			&[("__EXEC_ARGS__", exec_args)],
		)
	}

	/// The script [`LightsailRelease`] runs on the box: roll the unit onto the
	/// release the package bucket currently points at, and prove it serves.
	///
	/// The proof is three things at once, because each alone has read as
	/// success on a box that was not serving:
	///
	/// 1. The RUNNING process's own environment carries the expected deploy id,
	///    read out of `/proc/<MainPID>/environ`. A binary that downloaded but
	///    never launched, and a zero-exit `systemctl restart`, both look like
	///    success without this.
	/// 2. One request through the runtime's own port is answered. An `active` unit
	///    carrying the right id can still 502 every request.
	/// 3. `NRestarts` is unchanged across the whole attempt. Under
	///    `Restart=always` a crash-looping unit always has a live `MainPID`
	///    carrying the right id, and may answer one lucky request between
	///    restarts; only the restart counter tells that box apart from a
	///    healthy one.
	///
	/// The request targets loopback deliberately. With a hostname declared the
	/// firewall opens 80/443 only and Caddy fronts the runtime's port, so that
	/// port is reachable from the box alone, which is exactly "the runtime
	/// itself serves", independent of Caddy, DNS and certificate state.
	///
	/// The identity is the release's cid, `BEET_PACKAGE_CID`: the launch
	/// refuses to run any package record but the one it names, so a process
	/// carrying it is running exactly that release.
	///
	/// Idempotent: a box that already serves this release (a freshly rebuilt
	/// one, which pulled it at boot) is left alone rather than bounced, but it
	/// still has to pass the gate.
	///
	/// `poll` is the gap between attempts, and the script gives the unit
	/// `timeout` to appear and `timeout` again to converge, since a replaced
	/// box is still running cloud-init when the deploy arrives. The gate shares
	/// that budget: the converge loop IS the gate, there is no third loop.
	///
	/// Only ever scp'd and run as a file, never embedded in `user_data`, so it
	/// is outside `machine_config_hash` and editing it cannot replace the box.
	pub fn release_script(
		&self,
		stack: &ResolvedStack,
		package_cid: &Cid,
		timeout: Duration,
		poll: Duration,
	) -> String {
		self.unit_gate_script(
			stack,
			&format!(
				"expect={package_cid}\n\
				identity_ok() {{ [ \"$(running_env BEET_PACKAGE_CID)\" = \"$expect\" ]; }}"
			),
			r#"if identity_ok; then
	echo "beet: already serving $expect" >&2
else
	echo "beet: restarting $unit onto $expect" >&2
	systemctl restart "$unit" >&2 || true
fi"#,
			"$expect",
			"carrying release $expect",
			timeout,
			poll,
		)
	}

	/// The gate the release script converges on, ie everything except WHICH unit
	/// state counts as arrived.
	///
	/// `prelude` defines `identity_ok`, the extra test an attempt must pass;
	/// `restart` decides whether to bounce the unit at all; `success` is echoed
	/// once the gate passes and `failure` names what never happened.
	fn unit_gate_script(
		&self,
		stack: &ResolvedStack,
		prelude: &str,
		restart: &str,
		success: &str,
		failure: &str,
		timeout: Duration,
		poll: Duration,
	) -> String {
		let poll_secs = poll.as_secs().max(1);
		// at least the streak, so a tight budget cannot make the gate
		// unpassable by running out of attempts before it can be satisfied
		let attempts =
			(timeout.as_secs() / poll_secs).max(Self::RELEASE_STREAK as u64);
		Self::render_script(
			r#"#!/bin/bash
# Make the unit run what the stores now hold, and prove the process now running
# answers a request without crash looping underneath.
set -uo pipefail
unit=__APP__.service
__PRELUDE__

# a variable out of the RUNNING process's own environment
running_env() {
	local pid
	pid=$(systemctl show -p MainPID --value "$unit" 2>/dev/null)
	if [ -z "$pid" ] || [ "$pid" = 0 ]; then return 1; fi
	tr '\0' '\n' < "/proc/$pid/environ" | sed -n "s/^$1=//p"
}

restarts() {
	systemctl show -p NRestarts --value "$unit" 2>/dev/null
}

serves() {
	curl -fsS -o /dev/null --max-time 5 "http://127.0.0.1:__RUNTIME_PORT__/"
}

# a replaced box is still running cloud-init, so wait for the unit to exist
for _ in $(seq 1 __ATTEMPTS__); do
	systemctl cat "$unit" >/dev/null 2>&1 && break
	sleep __POLL__
done

# the TLS terminator starts here rather than at boot, since the apply that ran
# before this step is what opened 80/443 (see the caddy unit); a no-op on a box
# whose terminator is already up
tls_unit=__TLS_UNIT__
if [ -n "$tls_unit" ]; then
	for _ in $(seq 1 __ATTEMPTS__); do
		systemctl cat "$tls_unit" >/dev/null 2>&1 && break
		sleep __POLL__
	done
	systemctl start "$tls_unit" >&2 || true
fi

__RESTART__

# the gate is __STREAK__ CONSECUTIVE passes: one is luck (see RELEASE_STREAK),
# and a failed attempt starts the count again rather than discounting it
streak=0
for _ in $(seq 1 __ATTEMPTS__); do
	# read the restart counter first, so the comparison spans every check below
	# and any restart during the attempt invalidates it
	before=$(restarts)
	if [ "$(systemctl is-active "$unit")" = active ] &&
		identity_ok &&
		serves &&
		[ "$(restarts)" = "$before" ]; then
		streak=$((streak + 1))
		if [ "$streak" -ge __STREAK__ ]; then
			echo "__SUCCESS__"
			exit 0
		fi
	else
		streak=0
	fi
	sleep __POLL__
done

echo "beet: $unit never served __STREAK__ consecutive requests on port __RUNTIME_PORT__ __FAILURE__" >&2
systemctl status "$unit" --no-pager --lines=40 >&2 || true
exit 1
"#,
			stack,
			&[
				("__PRELUDE__", prelude),
				("__RESTART__", restart),
				("__SUCCESS__", success),
				("__FAILURE__", failure),
				("__ATTEMPTS__", &attempts.to_string()),
				("__STREAK__", &Self::RELEASE_STREAK.to_string()),
				("__POLL__", &poll_secs.to_string()),
				("__RUNTIME_PORT__", &self.runtime_port().to_string()),
				(
					"__TLS_UNIT__",
					if self.caddy_hostnames().is_empty() {
						""
					} else {
						"caddy.service"
					},
				),
			],
		)
	}

	/// Render a shell script template, substituting `__TOKEN__` placeholders.
	///
	/// Placeholders rather than `format!` because these scripts are dense with
	/// `${..}` and `{ .. }`, which `format!` would need escaped into
	/// illegibility. `__APP__` is shared by every script, so it is substituted
	/// here rather than passed by each caller.
	fn render_script(
		template: &str,
		stack: &ResolvedStack,
		tokens: &[(&str, &str)],
	) -> String {
		tokens
			.iter()
			.fold(
				template.replace("__APP__", Self::service_name(stack).as_str()),
				|script, (token, value)| script.replace(token, value),
			)
			.trim_end()
			.to_string()
	}

	/// The identity of the box's machine config: a digest of the rendered
	/// cloud-init script, which is exactly what terraform replaces the instance
	/// on.
	///
	/// This is what the access key's roll trigger keys on, so the key
	/// rolls with every machine-config change (a rebuild from a non-script
	/// change, ie a bundle resize, keeps its key). Keying it on the deploy id
	/// instead (as it once was) replaced the key every deploy, and since the
	/// instance interpolates the key into its `user_data` that alone forced a
	/// rebuild every deploy no matter what else was constant.
	///
	/// Not circular: the terraform *references* to the key are stable literals
	/// in this string, so hashing it says nothing about the key's value.
	fn machine_config_hash(user_data: &str) -> String {
		digest_ext::hex::<sha2::Sha256>(user_data.as_bytes())
	}
}

/// The package store as a box's fetch script dials it: an S3 bucket by the
/// box's own key, or one at another vendor (an [`R2BucketBlock`]) at its
/// endpoint, signed as the profile its parked pair is written into first.
#[derive(Debug, Clone)]
pub(crate) struct PackageBucket {
	/// The bucket's name.
	name: SmolStr,
	/// The S3-compatible endpoint, `None` for AWS's own.
	endpoint: Option<SmolStr>,
	/// The shared credentials profile the bucket is read as, `None` for the
	/// box's own key.
	profile: Option<SmolStr>,
	/// The shell writing that profile before the fetch, ie
	/// [`R2BucketBlock::credentials_stanza`].
	credentials: Option<String>,
}

impl PackageBucket {
	/// The bucket `decl` is, its profile written by `credentials`: a store
	/// signing as a profile no declaration parks is refused, since nothing on
	/// the box would write it.
	fn new(
		decl: &PackageStoreDecl,
		credentials: Option<String>,
	) -> Result<Self> {
		let name = decl.bucket_name()?;
		let StoreUri::S3 {
			endpoint, profile, ..
		} = decl.root()
		else {
			unreachable!("a bucket name is an s3 store's");
		};
		if let (Some(profile), None) = (profile, &credentials) {
			bevybail!(
				"the package store `{}` signs as the profile `{profile}`, \
				 which nothing on the box writes: declare it as an \
				 `<R2BucketBlock/>`, whose parked pair the fetch script writes \
				 there",
				decl.root()
			);
		}
		Self {
			name,
			endpoint: endpoint.clone(),
			profile: profile.clone(),
			credentials,
		}
		.xok()
	}

	/// Whether the bucket is AWS's, read by the box's own key and so granted
	/// in its policy.
	fn is_aws(&self) -> bool { self.endpoint.is_none() }

	/// The `aws s3 cp` arguments reaching the bucket, each trailed by a space:
	/// the endpoint and its `auto` region, and the profile.
	fn cp_args(&self) -> String {
		let endpoint = self.endpoint.iter().map(|endpoint| {
			format!("--endpoint-url '{endpoint}' --region auto ")
		});
		let profile = self
			.profile
			.iter()
			.map(|profile| format!("--profile '{profile}' "));
		endpoint.chain(profile).collect()
	}
}

#[cfg(test)]
impl PackageBucket {
	/// The S3 bucket every render test boots from.
	fn test() -> Self {
		Self {
			name: PackageStoreBlock::TEST_BUCKET.into(),
			endpoint: None,
			profile: None,
			credentials: None,
		}
	}
}

/// The terraform interpolation expressions the machine config carries, ie
/// `${aws_iam_access_key.xxx.id}`, resolved by terraform before the script
/// runs on the box. Every other `${..}` in the script is escaped, see
/// `escapes_shell_expansions_from_terraform`.
#[derive(Debug, Clone)]
pub(crate) struct MachineRefs {
	access_key_id: String,
	access_key_secret: String,
}

impl MachineRefs {
	/// Stand-in refs, for rendering a script outside an apply.
	#[cfg(test)]
	fn test() -> Self {
		Self {
			access_key_id: "${key_id}".into(),
			access_key_secret: "${key_secret}".into(),
		}
	}
}

impl Block for LightsailBlock {
	fn label(&self) -> &SmolStr { &self.label }

	/// Tofu variables the box's environment reads, ie the
	/// [`env_vars`](Self::env_vars), and the user authority its sshd trusts.
	fn variables(&self, _stack: &ResolvedStack) -> Vec<Variable> {
		self.env_vars
			.iter()
			.cloned()
			.chain([SshAuthority::user_ca_variable()])
			.collect()
	}

	fn runtime_label(&self) -> Option<&SmolStr> { Some(&self.label) }
}

/// The [`DeployRender`] render system, registered by [`InfraPlugin`] beside
/// the type registration.
impl LightsailBlock {
	/// Render the box, lowering the grants of what it reaches (its package
	/// store and its [`Reaches`]) and the secrets it reads into its runtime
	/// policy.
	pub(crate) fn render(
		mut scopes: AncestorQuery<&mut RenderScope>,
		stacks: StackQuery,
		blocks: Query<(Entity, &LightsailBlock)>,
		hosts: LightsailHosts,
		package_stores: PackageStoreQuery,
		reads: ReadsSecretsQuery,
		reaches: ReachesQuery,
		#[cfg(feature = "cloudflare_dns")] r2_buckets: Query<&R2BucketBlock>,
	) {
		for (entity, block) in blocks.iter() {
			let Ok(mut scope) = scopes.get_mut(entity) else {
				continue;
			};
			let block = match block.published(&hosts, entity) {
				Ok(block) => block,
				Err(err) => {
					scope.error(bevyhow!(
						"LightsailBlock '{}': {err}",
						block.label()
					));
					continue;
				}
			};
			let stack = stacks.resolve(entity);
			// the box pulls its release from the stack's package store
			let package = match package_stores.get(entity).and_then(|decl| {
				#[cfg(feature = "cloudflare_dns")]
				let credentials = r2_buckets
					.get(decl.entity())
					.ok()
					.map(|bucket| {
						bucket
							.credentials_stanza(&stack, Self::CREDENTIALS_FILE)
					})
					.transpose()?;
				#[cfg(not(feature = "cloudflare_dns"))]
				let credentials = None;
				PackageBucket::new(&decl, credentials)
					.map(|package| (decl.entity(), package))
			}) {
				Ok(package) => package,
				Err(err) => {
					scope.error(bevyhow!(
						"LightsailBlock '{}': {err}",
						block.label()
					));
					continue;
				}
			};
			let (package_entity, package) = package;
			let access = match reaches.access(&scope, entity, [package_entity])
			{
				Ok(access) => access,
				Err(err) => {
					scope.error(bevyhow!(
						"LightsailBlock '{}': {err}",
						block.label()
					));
					continue;
				}
			};
			let (deployment, config) = scope.cx();
			if let Err(err) = reads.of(entity).and_then(|secrets| {
				block.emit(
					&stack, &package, deployment, &access, &secrets, config,
				)
			}) {
				scope.error(bevyhow!(
					"LightsailBlock '{}': {err}",
					block.label()
				));
			}
		}
	}

	/// Emit the box's resources: the IAM identity and its key roll, the key
	/// pair, log group, instance, firewall, networking and outputs.
	fn emit(
		&self,
		stack: &ResolvedStack,
		package: &PackageBucket,
		deployment: &Deployment,
		access: &AccessGrants,
		secrets: &[ReadSecret],
		config: &mut terra::Config,
	) -> Result {
		// The machine bucket: the bootstrap pointer and the certificate store,
		// what the box needs before beet runs and keeps across a rebuild. In
		// the storage layer, so it exists before a release step writes the
		// pointer, and expendable, since a release rewrites the one and Caddy
		// reissues the other.
		let machine = terra::ResourceDef::new_primary(
			stack.resource_ident(self.build_label("machine")),
			AwsS3BucketDetails {
				force_destroy: Some(true),
				region: Some(stack.aws_region()?.clone()),
				..default()
			},
		);
		config.add_layer_resource(terra::Config::STORAGE_LAYER, &machine)?;

		// The box's RUNTIME identity: what the instance itself authenticates
		// as, for the binary it downloads at boot and the stores it serves.
		// Named `runtime-*` and not `deploy-*` because it is nothing to do with
		// the deploy credential; the deploy MINTS it, which is exactly what
		// every tier-2 identity in this account has in common.
		let boundary = RuntimeBoundary::arn(stack, config)?;
		let user_ident = stack.resource_ident(self.build_label("runtime-user"));
		let user = terra::ResourceDef::new_primary(
			user_ident.clone(),
			AwsIamUserDetails {
				name: user_ident.primary_identifier().clone(),
				// every principal a credentialed deploy creates is capped by
				// its stack name's boundary, which is what stops an `iam:*` on
				// names under this stack name from being a route to an
				// administrator
				permissions_boundary: boundary,
				..default()
			},
		);
		let user_name_ref = user.field_ref("name");

		// One least-privilege policy naming exactly the resources this box
		// uses, managed rather than inline: a user's inline policies share
		// 2048 bytes, which a box reaching an old backend and its successor
		// at once exceeds, and a managed one holds 6144. Lightsail cannot carry an IAM role (a hard service limit, which is
		// why this block issues a static key at all), so the key is the whole
		// security boundary and its scope is the only thing that bounds a
		// compromise. It previously carried `AmazonS3FullAccess` +
		// `AmazonDynamoDBFullAccess`, ie every bucket and every table in the
		// account, readable from the metadata service and from the unit file.
		//
		// IAM Roles Anywhere would retire the static key entirely, but it needs a
		// CA, cert issuance and renewal, and a credential helper on a box that is
		// rebuilt every deploy. Judged disproportionate for two resources; scope
		// and roll carry the weight instead.
		let policy_ident =
			stack.resource_ident(self.build_label("runtime-policy"));
		let policy_label = policy_ident.label().to_string();
		config.add_untyped_resource(
			Self::RUNTIME_POLICY_TYPE,
			&policy_label,
			&value!({
				"name": (policy_ident.primary_identifier().to_string()),
				"policy": (self.runtime_policy(
					stack,
					package,
					access,
					&secrets
						.iter()
						.map(ReadSecret::secret)
						.chain(self.ssh_host(stack).host_secrets())
						.collect::<Vec<_>>(),
				)?),
				"tags": (Value::from_serde(stack.tags())?)
			}),
		)?;
		let policy = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("runtime-policy-attachment")),
			AwsIamUserPolicyAttachmentDetails {
				user: user_name_ref.clone().into(),
				policy_arn: format!(
					"${{{}.{policy_label}.arn}}",
					Self::RUNTIME_POLICY_TYPE
				)
				.into(),
				..default()
			},
		);

		// access key for the user
		let key_ident = stack.resource_ident(self.build_label("runtime-key"));
		let access_key = terra::ResourceDef::new_secondary(
			key_ident.clone(),
			AwsIamAccessKeyDetails {
				user: user_name_ref.clone().into(),
				..default()
			},
		);
		let refs = MachineRefs {
			access_key_id: access_key.field_ref("id"),
			access_key_secret: access_key.field_ref("secret"),
		};

		// the machine config, rendered once and used twice: as the instance's
		// user data, and as the identity the key roll keys on.
		let user_data = self.build_user_data(stack, package, &refs)?;

		// Roll the access key with every machine-config change, bounding a
		// leaked credential to the next rebuild rather than forever (see
		// `machine_config_hash`).
		//
		// The trigger cannot be the instance itself: the instance's user data
		// interpolates the key, so the instance already depends on the key and
		// pointing back at it would be a cycle. A `terraform_data` carrying the
		// machine config's digest gives the ordering roll -> key -> instance,
		// and the coupling runs both ways: a machine change rolls the key, and
		// a rolled key changes the user data terraform renders, which replaces
		// the instance.
		let roll_ident =
			// the live resource's label, named before credentials rolled: renaming
			// it recreates the trigger, which replaces the key and the box
			stack.resource_ident(self.build_label("key-rotation"));
		let roll_label = roll_ident.label().to_string();
		config.add_untyped_resource(
			"terraform_data",
			&roll_label,
			&value!({
				"input": (Self::machine_config_hash(&user_data))
			}),
		)?;

		// The key pair a Lightsail instance requires, which grants nothing:
		// it imports the user authority's PUBLIC half, so no private key
		// exists to land in the state, and its holder can sign a login
		// anyway. The box's sshd never reads it (`AuthorizedKeysFile none`).
		// A rolled authority is a new pair name, as it is a new box.
		let keypair_ident = stack.resource_ident(self.build_label("keypair"));
		let keypair = terra::ResourceDef::new_secondary(
			keypair_ident.clone(),
			AwsLightsailKeyPairDetails {
				name_prefix: Some(keypair_ident.primary_identifier().clone()),
				public_key: Some(
					SshAuthority::user_ca_variable().tf_var_ref().into(),
				),
				..default()
			},
		);

		// log group the instance's CloudWatch agent forwards to; declared here so
		// `tofu destroy` removes it (the agent reuses the existing group rather
		// than auto-creating an unmanaged one that would leak on teardown). The
		// instance depends on it below: `user_data` names the group as a literal,
		// so without the edge tofu destroys both at once, the group vanishes
		// instantly while the box takes a while to terminate, and the agent's
		// next batch recreates it unmanaged. The same holds for each secret the
		// box reads at start, which nothing in `user_data` names: a box booting
		// before its parameter exists fails its first start.
		let log_group_ident = stack.resource_ident(self.build_label("logs"));
		let log_group = terra::ResourceDef::new_secondary(
			log_group_ident,
			AwsCloudwatchLogGroupDetails {
				name: Some(self.log_group(stack).into()),
				retention_in_days: Some(30),
				..default()
			},
		);

		// declare terraform variables for env_vars, and the ssh authority
		for variable in &self.env_vars {
			config.ensure_variable(
				variable.key().as_str(),
				variable.tf_declaration(),
			);
		}
		SshAuthority::declare_variable(config);

		// instance with self-provisioning user data
		let instance_ident = stack.resource_ident(self.build_label("instance"));
		let mut instance_details =
			AwsLightsailInstanceDetails {
				availability_zone: match &self.availability_zone {
					Some(zone) => zone.clone(),
					None => format!("{}a", stack.aws_region()?).into(),
				},
				blueprint_id: self.blueprint_id.clone(),
				bundle_id: self.bundle_id.clone(),
				name: instance_ident.primary_identifier().clone(),
				key_pair_name: Some(keypair.field_ref("name").into()),
				user_data: Some(user_data),
				// the group and the secrets outlive the box on teardown, and
				// exist before it boots, see above; so does the policy granting
				// its host key, so a refused policy fails the apply before a
				// replacement box exists
				depends_on: Some(
					[log_group.address(), policy.address()]
						.into_iter()
						.chain(secrets.iter().filter_map(|secret| {
							secret.parameter_address(stack)
						}))
						.map(SmolStr::from)
						.collect(),
				),
				tags: Some(stack.tags()),
				..default()
			};

		// enable dual-stack for IPv6 networking
		if matches!(self.networking, LightsailNetworking::Ipv6) {
			instance_details.ip_address_type = Some("dualstack".into());
		}

		let instance =
			terra::ResourceDef::new_secondary(instance_ident, instance_details);

		// tcp port helper for the firewall entries below. The cidrs are declared
		// explicitly rather than left for AWS to fill: `port_info` is set-typed,
		// so a server-side default the config does not state plans as `must be
		// replaced` on every apply.
		let tcp_port = |port: u16| {
			AwsLightsailInstancePublicPortsResourceBlockTypePortInfo {
				cidrs: Some(vec!["0.0.0.0/0".into()]),
				ipv6_cidrs: Some(vec!["::/0".into()]),
				from_port: port.into(),
				protocol: "tcp".into(),
				to_port: port.into(),
				..default()
			}
		};
		// Port 22 is always open: the management sshd by default, the beet ssh
		// TUI under `allow_ssh` (management moves to `management_ssh_port`).
		// With Caddy hostnames TLS terminates on 80/443 and proxies to the
		// runtime's internal port; without any its own port (`runtime_port`) is
		// opened directly so the binary is publicly reachable.
		let mut port_info = vec![tcp_port(22)];
		if self.allow_ssh {
			port_info.push(tcp_port(self.management_ssh_port));
		}
		if self.caddy_hostnames().is_empty() {
			port_info.push(tcp_port(self.runtime_port()));
		} else {
			port_info.extend([tcp_port(80), tcp_port(443)]);
		}
		let ports = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("ports")),
			AwsLightsailInstancePublicPortsDetails {
				instance_name: instance.field_ref("name").into(),
				port_info: Some(port_info),
				..default()
			},
		);

		// add core resources
		config
			.add_resource(&user)?
			.add_resource(&policy)?
			.add_resource(&access_key)?
			.xmap(|config| {
				// roll on the deploy-scoped trigger declared above
				config.set_lifecycle(
					"aws_iam_access_key",
					access_key.ident().label(),
					value!({
						"replace_triggered_by": [(format!("terraform_data.{roll_label}"))]
					}),
				)
			})?
			.add_resource(&keypair)?
			.add_resource(&log_group)?
			.add_resource(&instance)?
			.add_resource(&ports)?
			.xmap(|config| {
				// A replaced instance comes up with Lightsail's DEFAULT firewall
				// (22 + 80), so the rules must be re-applied with the box. The
				// resource refers to the instance by name, which does not change
				// across a rebuild, so without this the plan leaves ports alone
				// and state claims open ports AWS has closed: 443 shut is a 522
				// at the edge, and a shut `management_ssh_port` hangs the release
				// step until it exhausts its attempts.
				config.set_lifecycle(
					"aws_lightsail_instance_public_ports",
					ports.ident().label(),
					value!({
						"replace_triggered_by": [(instance.field("id"))]
					}),
				)
			})?;

		// conditionally add static IP resources and resolve public address
		let (public_address_value, ip_mode) = match &self.networking {
			LightsailNetworking::StaticIpv4 => {
				let ip_ident = stack.resource_ident(self.build_label("ip"));
				let static_ip = terra::ResourceDef::new_secondary(
					ip_ident.clone(),
					AwsLightsailStaticIpDetails {
						name: ip_ident.primary_identifier().clone(),
						..default()
					},
				);
				let ip_attach = terra::ResourceDef::new_secondary(
					stack.resource_ident(self.build_label("ip_attach")),
					AwsLightsailStaticIpAttachmentDetails {
						instance_name: instance.field_ref("name").into(),
						static_ip_name: static_ip.field_ref("name").into(),
						..default()
					},
				);
				let addr: Value = static_ip.field_ref("ip_address").into();
				config.add_resource(&static_ip)?.add_resource(&ip_attach)?;
				// re-attach static IP when instance is replaced
				config.set_lifecycle(
					"aws_lightsail_static_ip_attachment",
					ip_attach.ident().label(),
					value!({
						"replace_triggered_by": [(instance.field("id"))]
					}),
				)?;
				self.emit_dns(
					stack,
					config,
					&static_ip.field_ref("ip_address"),
					false,
				)?;
				(addr, "static_ipv4")
			}
			LightsailNetworking::Ipv6 => {
				let addr_ref = instance.field_ref("ipv6_addresses[0]");
				self.emit_dns(stack, config, &addr_ref, true)?;
				(addr_ref.into(), "ipv6")
			}
		};

		// outputs
		config
			.add_output("instance_name", terra::Output {
				value: instance.field_ref("name").into(),
				description: Some("The Lightsail instance name".into()),
				sensitive: None,
			})?
			.add_output("public_address", terra::Output {
				value: public_address_value,
				description: Some("The public address of the instance".into()),
				sensitive: None,
			})?
			.add_output("ssh_user", terra::Output {
				value: self.ssh_user().into(),
				description: Some("SSH user for the instance".into()),
				sensitive: None,
			})?
			.add_output("ip_mode", terra::Output {
				value: ip_mode.into(),
				description: Some("Networking mode of the instance".into()),
				sensitive: None,
			})?;

		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use beet_net::prelude::*;

	/// The rendered cloud-init user-data script for a block, ie the systemd unit
	/// the instance provisions itself with.
	fn build_user_data(block: &LightsailBlock) -> (String, TempDir) {
		let (stack, _deployment, dir) = ResolvedStack::default_local();
		let script = block
			.build_user_data(
				&stack,
				&PackageBucket::test(),
				&MachineRefs::test(),
			)
			.unwrap();
		(script.to_string(), dir)
	}

	/// The scope a lone `block` renders under a fresh local deploy zoned for
	/// `example.org`, granting nothing (no resource blocks declared beside it).
	fn render_block(block: &LightsailBlock) -> (RenderScope, TempDir) {
		let block = block.clone();
		RenderScope::test_render_zoned("example.org", move |parent| {
			parent.spawn(block);
			parent.spawn(PackageStoreBlock::test_store());
		})
	}

	/// The box survives a spike and leaves a reading behind: a swapfile, a
	/// ceiling on the runtime's own unit, and a per-minute sampler whose line
	/// is forwarded beside the runtime's log.
	///
	/// On 2026-09-30 prod was OOM-killed with 1913 MB, no swap, no ceiling and
	/// no sampler, so the kernel picked the victim and the only memory figure
	/// that existed anywhere was the one it printed on the way out.
	#[beet_core::test]
	fn the_box_degrades_rather_than_being_killed() {
		// the deployed bundle: `small_3_0` is the 1913 MB box prod runs on
		let (script, _dir) = build_user_data(
			&LightsailBlock::default().with_bundle_id("small_3_0"),
		);
		let script = script.as_str();
		// a spike has somewhere to go
		script.xpect_contains("mkswap /swapfile");
		script.xpect_contains("/swapfile none swap sw 0 0");
		// and the runtime alone is what gives way
		script.xpect_contains("MemoryMax=");
		script.xpect_contains("MemorySwapMax=");
		// sampled every minute, into its own forwarded stream
		script.xpect_contains("beet-infra-mem.timer");
		script.xpect_contains("OnUnitActiveSec=1min");
		script.xpect_contains("/var/log/beet-infra-mem.log");
		script.xpect_contains("\"log_stream_name\": \"beet-infra-mem\"");
		// every sample names the release it belongs to
		script.xpect_contains("BEET_PACKAGE_CID=");
		// and none of it can stop the box serving: cloud-init runs under
		// `set -e`, so a guard against a spike that aborted the boot would be
		// strictly worse than the spike. Each piece is independently fail-safe,
		// `setup_memory` backstops the rest, and a half-written swapfile is
		// removed rather than left for the next boot's `swapon`.
		script.xpect_contains("setup_memory || echo");
		script.xpect_contains("rm -f /swapfile");
		// it is installed BEFORE the unit, so the runtime has swap and the sampler
		// from its first second
		let (swap, unit) = (
			script.find("mkswap").unwrap(),
			script
				.find("systemctl enable --now beet-infra.service")
				.unwrap(),
		);
		swap.xpect_less_than(unit);
	}

	/// A box too small to carry a ceiling that is not hostile gets the swapfile
	/// and the sampler but NO ceiling.
	///
	/// `nano_3_0` is 512 MB, and the headroom every box owes its kernel, TLS
	/// terminator and log agent is more than that. Clamping a cap into what is
	/// left would hand the unit one below its own working set — beet idles at
	/// ~156 MB — so a guard against a rare spike would become a kill on ordinary
	/// traffic. The cheap halves still apply.
	#[beet_core::test]
	fn a_box_too_small_for_a_ceiling_gets_none() {
		let (script, _dir) = build_user_data(&LightsailBlock::default());
		let script = script.as_str();
		script.xnot().xpect_contains("MemoryMax=");
		script.xnot().xpect_contains("MemoryHigh=");
		// but it still degrades rather than dying, and still leaves a reading
		script.xpect_contains("mkswap /swapfile");
		script.xpect_contains("beet-infra-mem.timer");
	}

	/// A box booting from an R2 package bucket reads it as the bucket's
	/// parked read pair rather than its own AWS key: its policy names the two
	/// parameters and no S3 grant on the bucket, its fetch script writes the
	/// pair into the bucket's profile and dials the account's endpoint as it,
	/// and its unit names the file that profile lives in.
	#[cfg(feature = "cloudflare_dns")]
	#[beet_core::test]
	fn reads_an_r2_package_bucket_as_its_parked_pair() {
		let bucket = R2BucketBlock::new("package")
			.with_accept_data_loss(true)
			.with_read_only(true);
		let (scope, _dir) = RenderScope::test_render_zoned("example.org", {
			let bucket = bucket.clone();
			move |parent| {
				parent.spawn(LightsailBlock::default());
				parent.spawn((
					bucket,
					PackageStoreBlock,
					CloudflareAccount::new("acct123"),
				));
			}
		});
		let (stack, _deployment, config) = scope.finish().unwrap();
		let parameters =
			[bucket.access_key_secret(), bucket.secret_key_secret()]
				.map(|secret| stack.secret_path(&secret));
		let policy = config
			.resources_of_type("aws_iam_policy")
			.map(|(_, body)| {
				body.get("policy").unwrap().as_str().unwrap().to_string()
			})
			.collect::<Vec<_>>()
			.join("\n");
		let region = stack.aws_region().unwrap();
		policy
			.as_str()
			.xpect_contains(&format!(
				r#""Sid":"DeclaredParameters","Effect":"Allow","Action":["ssm:GetParameter"],"Resource":["arn:aws:ssm:{region}:*:parameter{}","arn:aws:ssm:{region}:*:parameter{}"]"#,
				parameters[0], parameters[1]
			))
			.xnot()
			.xpect_contains(&format!(
				"arn:aws:s3:::{}",
				bucket.bucket_name(&stack)
			));
		let user_data = config
			.resources_of_type("aws_lightsail_instance")
			.map(|(_, body)| {
				body.get("user_data").unwrap().as_str().unwrap().to_string()
			})
			.collect::<String>();
		user_data
			.as_str()
			.xpect_contains(&parameters[0])
			.xpect_contains(&parameters[1])
			.xpect_contains("awk -v section='[package]'")
			.xpect_contains(&format!(
				"aws s3 cp --no-progress --endpoint-url 'https://acct123.r2.cloudflarestorage.com' --region auto --profile 'package' \"s3://{}/",
				bucket.bucket_name(&stack)
			))
			.xpect_contains(&format!(
				"Environment=AWS_SHARED_CREDENTIALS_FILE={}",
				LightsailBlock::CREDENTIALS_FILE
			));
	}

	/// A package store signing as a profile nothing on the box writes is
	/// refused at render, naming the declaration that would write it.
	#[beet_core::test]
	fn refuses_a_profile_nothing_parks() {
		let (scope, _dir) = RenderScope::test_render_zoned(
			"example.org",
			|parent| {
				parent.spawn(LightsailBlock::default());
				parent.spawn((
					StoreUriBlock::new(
						"package",
						StoreUri::parse(
							"s3://package?endpoint=https://acct123.r2.cloudflarestorage.com&profile=package",
						)
						.unwrap(),
					),
					PackageStoreBlock,
				));
			},
		);
		scope
			.finish()
			.unwrap_err()
			.to_string()
			.xpect_contains("signs as the profile `package`")
			.xpect_contains("R2BucketBlock");
	}

	/// The rendered terraform config json for a block.
	fn build_json(block: &LightsailBlock) -> String {
		let (scope, _dir) = render_block(block);
		scope.finish().unwrap().2.to_json_string()
	}

	/// The `terraform_data` input the access key's replacement is triggered by,
	/// ie the identity of the box's machine config. Each call is its own
	/// deploy, so two calls on one block ARE two deploys of the same machine.
	fn roll_input(block: &LightsailBlock) -> String {
		let (scope, _dir) = render_block(block);
		let label = scope
			.stack()
			.resource_ident(block.build_label("key-rotation"))
			.label()
			.to_string();
		scope.finish().unwrap().2.to_json()["resource"]["terraform_data"]
			[label.as_str()]["input"]
			.as_str()
			.unwrap()
			.to_string()
	}

	/// `allow_ssh`: the TUI takes 22 (`BEET_SSH_PORT=22`), cloud-init relocates
	/// the management sshd before the unit starts, the firewall opens the
	/// management port and the box's ssh identity names it. Without it the
	/// sshd keeps 22.
	#[beet_core::test]
	fn allow_ssh_takes_22_and_relocates_management() {
		let block = LightsailBlock::default().with_allow_ssh(true);
		let (script, _dir) = build_user_data(&block);
		let relocation = "sshd_config.d/90-beet-management.conf";
		script
			.as_str()
			.xpect_contains("Environment=BEET_SSH_PORT=22")
			.xpect_contains("echo 'Port 2222' > /etc/ssh/")
			.xpect_contains(relocation);
		// the relocation runs before the unit claims 22
		let sshd_move = script.find(relocation).unwrap();
		let unit_start = script.find("systemctl enable --now").unwrap();
		(sshd_move < unit_start).xpect_true();
		build_json(&block).xpect_contains("2222");
		block.sshd_port().xpect_eq(2222);
		let (script, _dir) = build_user_data(&LightsailBlock::default());
		script.as_str().xnot().xpect_contains(relocation);
		LightsailBlock::default().sshd_port().xpect_eq(22);
	}

	/// A box boots http, and the ssh terminal where it allows ssh, unless its
	/// bootstrap names its servers, and binds every declaration remotely:
	/// never a launch's every declared server, nor a table as a directory on
	/// the box.
	#[beet_core::test]
	fn boots_its_servers_remotely() {
		let (script, _dir) = build_user_data(&LightsailBlock::default());
		script
			.as_str()
			.xpect_contains("app --server=http\n")
			.xpect_contains("Environment=BEET_SERVICE_ACCESS=remote");
		let (script, _dir) =
			build_user_data(&LightsailBlock::default().with_allow_ssh(true));
		script.as_str().xpect_contains("--server=http,ssh");
	}

	/// The hostnames a box publishes are its `DnsRecord` children its stage
	/// names, after its own, so a `dev` deploy never takes a production name.
	#[cfg(feature = "cloudflare_dns")]
	#[beet_core::test]
	fn publishes_the_records_its_stage_names() {
		let json = |stage: &str| {
			RenderScope::test_json_staged("example.org", stage, |parent| {
				parent.spawn(PackageStoreBlock::test_store());
				parent.spawn((LightsailBlock::default(), children![
					DnsRecord {
						authority: "example.org".into(),
						proxied: true,
						stage: Some(StageName::PROD),
					},
					DnsRecord {
						authority: "dev.example.org".into(),
						proxied: true,
						stage: Some(StageName::DEV),
					},
					DnsRecord {
						authority: "status.example.org".into(),
						..default()
					},
				]));
			})
		};
		json("prod")
			.xpect_contains("example.org, status.example.org {")
			.xnot()
			.xpect_contains("dev.example.org");
		json("dev")
			.xpect_contains("dev.example.org, status.example.org {")
			.xnot()
			.xpect_contains("\"example.org\"");
	}

	/// A `CaddyHost` child is served and publishes no record, so a host
	/// moving between it and a `DnsRecord`, to another compute or back,
	/// leaves the Caddyfile, and with it the box, as it was; one naming
	/// another stage is not served.
	#[cfg(feature = "cloudflare_dns")]
	#[beet_core::test]
	fn serves_a_host_it_publishes_no_record_for() {
		let json = |stage: &str, published: bool| {
			RenderScope::test_json_staged("example.org", stage, |parent| {
				parent.spawn(PackageStoreBlock::test_store());
				let mut block =
					parent.spawn((LightsailBlock::default(), children![
						DnsRecord {
							authority: "app.example.org".into(),
							..default()
						},
					]));
				match published {
					true => block.with_child(DnsRecord {
						authority: "example.org".into(),
						stage: Some(StageName::PROD),
						..default()
					}),
					false => block.with_child(CaddyHost {
						authority: "example.org".into(),
						stage: Some(StageName::PROD),
					}),
				};
			})
		};
		json("prod", false)
			.xpect_contains("app.example.org, example.org {")
			.xnot()
			.xpect_contains("\"example.org\"");
		json("prod", true)
			.xpect_contains("app.example.org, example.org {")
			.xpect_contains("\"example.org\"");
		json("dev", false)
			.xpect_contains("app.example.org {")
			.xnot()
			.xpect_contains("example.org, ");
	}

	/// A code-only deploy renders the SAME box, so terraform plans no change to
	/// the instance and the running unit is rolled onto the new binary instead
	/// (`<LightsailRelease/>`).
	///
	/// The whole terraform config is compared, not just the user data: anything
	/// deploy-varying anywhere in it would replace or update a resource, and the
	/// instance in particular cannot be updated in place at all. The box is
	/// burstable and starts every life with ZERO burst credit, so a rebuild does
	/// the heaviest work of the instance's life (a `dnf install`, an ~80MB pull,
	/// a Let's Encrypt issuance) clamped to the 20% baseline.
	#[beet_core::test]
	fn code_only_deploy_renders_one_box() {
		let block = LightsailBlock::default().with_allow_ssh(true);
		// two renders, each its own deploy id and timestamp
		let (first_scope, _dir) = render_block(&block);
		let (second_scope, _second_dir) = render_block(&block);
		let (stack, first, first_config) = first_scope.finish().unwrap();
		let (_stack, second, second_config) = second_scope.finish().unwrap();
		first.deploy_id().xpect_not_eq(*second.deploy_id());
		first_config
			.to_json_string()
			.xpect_eq(second_config.to_json_string());
		// the release it serves is resolved per start from its machine
		// bucket's pointer, and named nowhere in the machine config
		block
			.build_user_data(
				&stack,
				&PackageBucket::test(),
				&MachineRefs::test(),
			)
			.unwrap()
			.as_str()
			.xpect_contains(LightsailBlock::RELEASE_POINTER)
			.xnot()
			.xpect_contains(&first.deploy_id().to_string())
			.xnot()
			.xpect_contains("Environment=BEET_PACKAGE");
	}

	/// A machine-config change DOES rebuild the box, and rolls the access key
	/// with it, so a leaked credential is bounded by the next machine-config
	/// change rather than living forever.
	///
	/// Keying roll on the deploy id instead (as it once was) replaced the
	/// key every deploy, and since the instance interpolates the key into its
	/// user data, that alone forced a rebuild every deploy no matter what else
	/// was constant.
	#[beet_core::test]
	fn machine_config_change_rebuilds_and_rolls() {
		let block = LightsailBlock::default();
		// same machine, two deploys: no roll, so no new user data, so no
		// replacement
		roll_input(&block).xpect_eq(roll_input(&block));
		// a different machine: a new key, and the user data that carries it
		roll_input(&block.clone().with_allow_ssh(true))
			.xpect_not_eq(roll_input(&block));
		roll_input(&block.clone().with_runtime_port(9001))
			.xpect_not_eq(roll_input(&block));
	}

	/// A rebuild re-applies the firewall, because a replaced instance comes up
	/// with Lightsail's DEFAULT rules rather than the rendered ones.
	///
	/// The ports resource names the instance by NAME, which survives a rebuild,
	/// so nothing in its own config diffs and the plan leaves it untouched:
	/// state then claims ports AWS has closed. Live, a `--store` -> `--repo`
	/// change to the launch argv replaced the prod box and silently reset it to
	/// 22 + 80, which shut 443 (`522` at the edge, prod down) and shut the
	/// management ssh port (the release step hung until it ran out of attempts).
	#[cfg(feature = "cloudflare_dns")]
	#[beet_core::test]
	fn rebuilding_the_box_reapplies_the_firewall() {
		let block = LightsailBlock::default()
			.with_allow_ssh(true)
			.with_dns(DnsProvider::cloudflare("example.org"));
		let (scope, _dir) = render_block(&block);
		let stack = scope.stack().clone();
		let ports_label = stack
			.resource_ident(block.build_label("ports"))
			.label()
			.to_string();
		let instance_label = stack
			.resource_ident(block.build_label("instance"))
			.label()
			.to_string();
		let config = scope.finish().unwrap().2.to_json();
		let ports = &config["resource"]["aws_lightsail_instance_public_ports"]
			[ports_label.as_str()];
		ports["lifecycle"]["replace_triggered_by"][0]
			.as_str()
			.unwrap()
			.xpect_eq(&format!("aws_lightsail_instance.{instance_label}.id"));
		// the rules the rebuild must restore, ie every port the box needs to be
		// reachable on: without 443 the edge cannot reach the origin at all
		ports["port_info"]
			.as_list()
			.unwrap()
			.iter()
			.map(|port| port["from_port"].as_u64().unwrap())
			.collect::<Vec<_>>()
			.xtap(|ports| ports.sort())
			.xpect_eq(vec![22, 80, 443, u64::from(block.management_ssh_port)]);
	}

	/// The box's grant is a managed policy attached to its user, never an
	/// inline one: a user's inline policies share 2048 bytes, which a box
	/// reaching an old backend and its successor at once exceeded
	/// (`LimitExceeded` at a cutover's apply, after the old box was gone).
	#[beet_core::test]
	fn grants_through_a_managed_policy() {
		let block = LightsailBlock::default();
		let (scope, _dir) = render_block(&block);
		let config = scope.finish().unwrap().2;
		config
			.resources_of_type("aws_iam_user_policy")
			.count()
			.xpect_eq(0);
		config
			.resources_of_type("aws_iam_policy")
			.count()
			.xpect_eq(1);
		config
			.resources_of_type("aws_iam_user_policy_attachment")
			.map(|(_, body)| body.get("policy_arn").unwrap().to_string())
			.collect::<String>()
			.xpect_contains("${aws_iam_policy.");
	}

	/// The log group is destroyed only after the box: `user_data` names it as
	/// a literal, so the edge has to be explicit. Without it a teardown deleted
	/// the group while the terminating box's agent was still shipping, which
	/// recreated it unmanaged (`/beet-site/main-lightsail/dev` survived a
	/// `beet-destroy` that removed everything else).
	#[beet_core::test]
	fn teardown_removes_the_log_group_after_the_box() {
		let block = LightsailBlock::default();
		let (scope, _dir) = render_block(&block);
		let stack = scope.stack().clone();
		let instance_label = stack
			.resource_ident(block.build_label("instance"))
			.label()
			.to_string();
		let logs_label = stack
			.resource_ident(block.build_label("logs"))
			.label()
			.to_string();
		let config = scope.finish().unwrap().2.to_json();
		config["resource"]["aws_lightsail_instance"][instance_label.as_str()]
			["depends_on"][0]
			.as_str()
			.unwrap()
			.xpect_eq(&format!("aws_cloudwatch_log_group.{logs_label}"));
		config["resource"]["aws_lightsail_instance"][instance_label.as_str()]
			["depends_on"][1]
			.as_str()
			.unwrap()
			.xpect_starts_with("aws_iam_user_policy_attachment.");
	}

	/// The stack's log group owns retention; the box's CloudWatch agent only
	/// ships lines.
	///
	/// On 2026-10-15 a rebuilt prod box's agent (1.300071.0) logged
	/// `AccessDeniedException ... logs:DescribeLogGroups` at every boot: each
	/// `collect_list` entry carried `retention_in_days`, so the agent tried to
	/// manage a retention tofu already sets, with an identity never granted it.
	#[beet_core::test]
	fn the_stack_owns_log_retention() {
		let block = LightsailBlock::default();
		let (script, _dir) = build_user_data(&block);
		script.as_str().xnot().xpect_contains("retention_in_days");

		let (scope, _dir) = render_block(&block);
		let logs_label = scope
			.stack()
			.resource_ident(block.build_label("logs"))
			.label()
			.to_string();
		let rendered = scope.finish().unwrap().2;
		let json = rendered.to_json_string();
		let config = rendered.to_json();
		config["resource"]["aws_cloudwatch_log_group"][logs_label.as_str()]
			["retention_in_days"]
			.as_i64()
			.unwrap()
			.xpect_eq(30);
		json.as_str()
			.xnot()
			.xpect_contains("logs:DescribeLogGroups")
			.xnot()
			.xpect_contains("logs:PutRetentionPolicy");
	}

	/// The box's fetch script and the artifacts client name the SAME pointer,
	/// and the launcher loads the identity that pointer publishes.
	///
	/// This is the one join between the two processes: the deploy writes the
	/// pointer, the machine reads it, and they never speak otherwise. A drift
	/// here is a box that boots the version it was built with forever.
	#[beet_core::test]
	fn machine_reads_the_pointer_the_deploy_writes() {
		let block = LightsailBlock::default();
		let (script, _dir) = build_user_data(&block);
		let (stack, _deployment, _stack_dir) = ResolvedStack::default_local();
		script
			.as_str()
			.xpect_contains(&format!(
				"s3://{}/{}",
				block.machine_bucket(&stack),
				LightsailBlock::RELEASE_POINTER
			))
			.xpect_contains(&format!(
				"aws s3 cp --no-progress \"s3://{}/${}\"",
				PackageStoreBlock::TEST_BUCKET,
				LightsailBlock::RUNTIME_KEY_VAR
			))
			// a pointer missing the key lands in the narrated keep-serving
			// path rather than aborting the fetch under `set -u`. Escaped
			// `$${..}`, since terraform reads the rendered script as a string
			// and a `:-` inside a real interpolation is a parse error, not a
			// mis-render: unescaped, `tofu validate` rejects the whole config.
			.xpect_contains(&format!(
				"[ -z \"$${{{}:-}}\" ]",
				LightsailBlock::RUNTIME_KEY_VAR
			))
			// the launcher exports the pointer's identity into the process
			.xpect_contains(". /etc/beet-infra/release.env");
	}

	/// Terraform reads `user_data` as a string, so every `${..}` in it is an
	/// interpolation. The only ones that may survive unescaped are the terraform
	/// refs this block deliberately injects (the access key pair and any declared
	/// variables); every shell expansion is escaped.
	///
	/// REGRESSION: an unescaped `${BEET_ARTIFACT_KEY:-}` in the release fetcher
	/// made `tofu validate` fail the whole config with "Extra characters after
	/// interpolation expression", ie no deploy at all.
	#[beet_core::test]
	fn escapes_shell_expansions_from_terraform() {
		let (stack, deployment, _dir) = ResolvedStack::default_local();
		let script = LightsailBlock::default()
			.build_user_data(
				&stack,
				&PackageBucket::test(),
				&MachineRefs::test(),
			)
			.unwrap();
		// every unescaped `${` is one of the injected terraform refs
		script
			.match_indices("${")
			.filter(|(index, _)| !script[..*index].ends_with('$'))
			.map(|(index, _)| {
				script[index..].split('}').next().unwrap_or_default()
			})
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"${key_id",
				"${key_secret",
				"${var.ssh_user_ca",
				"${key_id",
				"${key_secret",
			]);
	}

	/// The gate needs [`RELEASE_STREAK`](LightsailBlock::RELEASE_STREAK)
	/// CONSECUTIVE passes, and a failed attempt starts the count again.
	///
	/// One pass is luck: prod's own first ten seconds after a deploy have
	/// alternated `200` and `500` on the very route the gate polls, and a single
	/// lucky poll reports that as a served box. A tight budget must not make the
	/// streak unreachable either, so the attempt count never falls below it.
	#[beet_core::test]
	fn the_release_gate_needs_consecutive_passes() {
		let (stack, _deployment, _dir) = ResolvedStack::default_local();
		let streak = LightsailBlock::RELEASE_STREAK.to_string();
		LightsailBlock::default()
			.release_script(
				&stack,
				&Cid::raw(b"my-release"),
				Duration::from_secs(60),
				Duration::from_secs(5),
			)
			.as_str()
			.xpect_contains("streak=0")
			.xpect_contains("streak=$((streak + 1))")
			.xpect_contains(&format!("[ \"$streak\" -ge {streak} ]"))
			.xpect_contains(&format!(
				"never served {streak} consecutive requests"
			));
		// a budget smaller than the streak still leaves it reachable
		LightsailBlock::default()
			.release_script(
				&stack,
				&Cid::raw(b"my-release"),
				Duration::from_secs(1),
				Duration::from_secs(5),
			)
			.as_str()
			.xpect_contains(&format!("seq 1 {streak}"));
	}

	/// The release step proves the RUNNING process carries the release's cid,
	/// read out of its own environment, AND that it answers a request without a
	/// restart underneath.
	///
	/// A downloaded file, a zero-exit `systemctl restart` and an `active` unit
	/// all look like success while the box serves the previous binary or crash
	/// loops. Even the live process's id is not enough on its own: under
	/// `Restart=always` a crash-looping unit always has a `MainPID` carrying
	/// the right id, which is how a deploy once exited 0 onto a box that 502'd
	/// and restarted ~340 times. It is also idempotent, so a freshly rebuilt
	/// box (which pulled this release at boot) is confirmed rather than
	/// bounced.
	#[beet_core::test]
	fn release_proves_the_running_process() {
		let (stack, _deployment, _dir) = ResolvedStack::default_local();
		LightsailBlock::default()
			.release_script(
				&stack,
				&Cid::raw(b"my-release"),
				Duration::from_secs(60),
				Duration::from_secs(5),
			)
			.as_str()
			.xpect_contains(&format!("expect={}", Cid::raw(b"my-release")))
			.xpect_contains("/proc/$pid/environ")
			.xpect_contains("$(running_env BEET_PACKAGE_CID)")
			.xpect_contains("unit=beet-infra.service")
			// the runtime's own port, on loopback: past Caddy, DNS and certs
			.xpect_contains(&format!(
				"curl -fsS -o /dev/null --max-time 5 \"http://127.0.0.1:{}/\"",
				LightsailBlock::default().runtime_port()
			))
			// a crash loop that answers one lucky request still fails
			.xpect_contains("systemctl show -p NRestarts --value \"$unit\"")
			.xpect_contains("before=$(restarts)")
			.xpect_contains("[ \"$(restarts)\" = \"$before\" ]")
			// idempotent: an already-current box is left alone
			.xpect_contains("beet: already serving $expect")
			// 60s of 5s attempts
			.xpect_contains("seq 1 12");
	}

	/// The gate probes the port the unit was told to listen on.
	///
	/// The release script is scp'd and run as a file, never embedded in
	/// `user_data`, so it is outside `machine_config_hash` and this phase's
	/// edit cannot replace the box.
	#[beet_core::test]
	fn release_probes_the_declared_port() {
		let (stack, _deployment, _dir) = ResolvedStack::default_local();
		let block = LightsailBlock::default().with_runtime_port(9001);
		block
			.release_script(
				&stack,
				&Cid::raw(b"my-release"),
				Duration::from_secs(60),
				Duration::from_secs(5),
			)
			.as_str()
			.xpect_contains("http://127.0.0.1:9001/")
			.xnot()
			.xpect_contains(
				&LightsailBlock::default().runtime_port().to_string(),
			);
		// the machine config never sees the release script
		build_user_data(&block)
			.0
			.as_str()
			.xnot()
			.xpect_contains("127.0.0.1:9001");
	}

	/// The AWS pair rides the 0600 env file, and the unit names neither half.
	/// A unit file is world-readable by convention and `systemctl cat` prints
	/// it to any local user, and the pair is what a boundary bounds rather than
	/// what it hides, so keeping it out of a 0644 file is the other half of the
	/// job.
	#[beet_core::test]
	fn the_unit_names_no_credential() {
		let (script, _dir) = build_user_data(&LightsailBlock::default());
		let unit = script
			.split_once("/etc/systemd/system/")
			.map(|(_, rest)| rest.to_string())
			.unwrap();
		// the unit half of the script mentions neither half of the pair
		unit.as_str()
			.xnot()
			.xpect_contains("Environment=AWS_ACCESS_KEY_ID")
			.xnot()
			.xpect_contains("Environment=AWS_SECRET_ACCESS_KEY");
		// while the env file carries both, and the region stays ambient
		script
			.as_str()
			.xpect_contains("AWS_ACCESS_KEY_ID=")
			.xpect_contains("AWS_SECRET_ACCESS_KEY=")
			.xpect_contains("Environment=AWS_REGION=");
	}

	/// The box reads exactly the stack secrets its `ReadsSecrets` names, and
	/// the ssh host key and certificate its sshd serves: decrypted through
	/// parameter store alone, in its own policy and in the stage's runtime
	/// boundary. Never the stack's prefix, never a secret it does not name,
	/// and never a sibling compute's grant. It also boots after that
	/// parameter, and after no other.
	#[beet_core::test]
	fn the_box_reads_exactly_its_secrets() {
		let host_key = SecretBlock::new("ssh-host-key", "BEET_SSH_HOST_KEY");
		let other = SecretBlock::new("other-secret", "OTHER_SECRET");
		let (scope, _dir) = RenderScope::test_render(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			parent.spawn(host_key.test_index(1));
			parent.spawn(other.test_index(1));
			let reads = parent.spawn(host_key.clone()).id();
			parent.spawn(other.clone());
			parent
				.spawn((LightsailBlock::default(), ReadsSecrets(vec![reads])));
			parent.spawn(LambdaBlock::default());
		});
		let (stack, _deployment, config) = scope.finish().unwrap();
		let depends_on = config
			.resources_of_type("aws_lightsail_instance")
			.map(|(_, body)| body.get("depends_on").unwrap().to_string())
			.collect::<String>();
		depends_on
			.as_str()
			.xpect_contains(&host_key.parameter_address(&stack))
			.xnot()
			.xpect_contains(&other.parameter_address(&stack));
		let arn = |name: String| {
			format!(
				"arn:aws:ssm:{}:*:parameter{name}",
				stack.aws_region().unwrap()
			)
		};
		let parameter = [stack.secret_path(&SecretRef::new("ssh-host-key"))]
			.into_iter()
			.chain(
				LightsailBlock::default()
					.ssh_host(&stack)
					.parameter_names(&stack),
			)
			.map(arn)
			.collect::<Vec<_>>()
			.join(r#"",""#);
		let policies = |resource_type: &str| {
			config
				.resources_of_type(resource_type)
				.map(|(_, body)| {
					body.get("policy").unwrap().as_str().unwrap().to_string()
				})
				.collect::<Vec<_>>()
				.join("\n")
		};
		policies("aws_iam_policy")
			.as_str()
			.xpect_contains(&format!(r#""Resource":["{parameter}"]"#))
			.xpect_contains(r#""Action":["ssm:GetParameter"]"#)
			.xpect_contains("kms:Decrypt")
			.xpect_contains(&format!(
				r#""kms:ViaService":"ssm.{}.amazonaws.com""#,
				stack.aws_region().unwrap()
			))
			.xnot()
			.xpect_contains("other-secret")
			.xnot()
			.xpect_contains(&format!("{}/*", stack.secret_scope().prefix()))
			.xnot()
			.xpect_contains("ssm:*");
		// the rollup lambda beside it reads no secret
		policies("aws_iam_role_policy")
			.as_str()
			.xnot()
			.xpect_contains("ssm:");
		// and the boundary a deploy converges carries the same one parameter
		RuntimeBoundary::new(stack.name().clone(), stack.stage().clone())
			.lower(&config)
			.unwrap()
			.to_json()
			.to_json_string()
			.xpect_contains(&parameter)
			.xnot()
			.xpect_contains("other-secret");
	}

	/// A box naming the package's runtime key reads exactly its parameter,
	/// which `<EnsureRuntimeKey/>` minted ahead of the apply, so the box
	/// boots after no parameter of the apply's own for it.
	#[cfg(all(feature = "deploy", not(target_arch = "wasm32")))]
	#[beet_core::test]
	fn the_box_reads_the_runtime_key() {
		let (scope, _dir) = RenderScope::test_render(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			let key = parent.spawn(RuntimeKey::default()).id();
			let group = StackDeployGroup::spawn_test(parent);
			parent.spawn((EnsureRuntimeKey, MemberOf(group)));
			parent.spawn((LightsailBlock::default(), ReadsSecrets(vec![key])));
		});
		let (stack, _deployment, config) = scope.finish().unwrap();
		let parameter = format!(
			"arn:aws:ssm:{}:*:parameter{}",
			stack.aws_region().unwrap(),
			stack.secret_path(&SecretRef::new(RuntimeKey::LABEL))
		);
		config
			.resources_of_type("aws_iam_policy")
			.map(|(_, body)| {
				body.get("policy").unwrap().as_str().unwrap().to_string()
			})
			.collect::<String>()
			.xpect_contains(&parameter)
			.xnot()
			.xpect_contains(&format!("{}/*", stack.secret_scope().prefix()));
		config
			.resources_of_type("aws_lightsail_instance")
			.map(|(_, body)| body.get("depends_on").unwrap().to_string())
			.collect::<String>()
			.xnot()
			.xpect_contains(SecretBlock::RESOURCE_TYPE);
	}

	/// A compute names only `<SecretBlock/>`s of its own stack, and a compute
	/// that cannot grant a secret refuses one at render rather than booting a
	/// runtime denied its first read.
	#[beet_core::test]
	fn reads_secrets_is_checked_at_render() {
		let (scope, _dir) = RenderScope::test_render(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			let not_a_secret = parent.spawn(LambdaBlock::default()).id();
			parent.spawn((
				LightsailBlock::default(),
				ReadsSecrets(vec![not_a_secret]),
			));
		});
		scope
			.finish()
			.unwrap_err()
			.to_string()
			.xpect_contains("no `<SecretBlock/>` or `<RuntimeKey/>`");
		let (scope, _dir) = RenderScope::test_render(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			let block = SecretBlock::new("ssh-host-key", "BEET_SSH_HOST_KEY");
			parent.spawn(block.test_index(1));
			let secret = parent.spawn(block).id();
			parent.spawn((LambdaBlock::default(), ReadsSecrets(vec![secret])));
		});
		scope
			.finish()
			.unwrap_err()
			.to_string()
			.xpect_contains("only a `LightsailBlock` grants");
	}

	/// The IAM user carries ONE inline policy naming exactly the resources the
	/// box uses, and none of the account-wide managed policies.
	///
	/// Lightsail cannot carry an IAM role, so this key is the whole security
	/// boundary: it used to grant `AmazonS3FullAccess` + `AmazonDynamoDBFullAccess`,
	/// ie every bucket and table in the account, from a key readable via the
	/// instance metadata service and the unit file.
	#[beet_core::test]
	fn grants_only_least_privilege_policies() {
		let block = LightsailBlock::default();
		let (scope, _dir) = RenderScope::test_render({
			let block = block.clone();
			move |parent| {
				parent.spawn(PackageStoreBlock::test_store());
				let app = parent
					.spawn(
						S3BucketBlock::new("app").with_accept_data_loss(true),
					)
					.id();
				let analytics =
					parent.spawn(DynamoTableBlock::new("analytics")).id();
				parent.spawn((block, Reaches(vec![app, analytics])));
			}
		});
		let stack = scope.stack().clone();
		let deployment = scope.deployment().clone();
		let json = scope.finish().unwrap().2.to_json_string();
		json.as_str()
			// scoped to the resources the stack DECLARED, resolved through the
			// one naming composition rather than restated on the block.
			.xpect_contains(&format!(
				"arn:aws:s3:::{}/*",
				stack.resource_name("app")
			))
			.xpect_contains(&format!(
				"arn:aws:s3:::{}/*",
				PackageStoreBlock::TEST_BUCKET
			))
			.xpect_contains(&format!(
				"table/{}",
				stack.resource_name("analytics")
			))
			.xpect_contains(&block.log_group(&stack))
			// and never account-wide
			.xnot()
			.xpect_contains("AmazonS3FullAccess")
			.xnot()
			.xpect_contains("AmazonDynamoDBFullAccess")
			.xnot()
			.xpect_contains("CloudWatchAgentServerPolicy");
	}

	/// A grant's [`AccessPermissions`] is REAL: the same kind lowers to a
	/// different action set per level, so a resource declaring read-only access
	/// cannot be written through the box's identity.
	///
	/// The live pair is the other way around (a read bucket, a read/write
	/// table), and both are covered by
	/// [`grants_only_least_privilege_policies`]; this pins the arms that pair
	/// does not reach.
	#[beet_core::test]
	fn lowers_permissions_per_grant() {
		let (stack, deployment, _dir) = ResolvedStack::default_local();
		let policy = LightsailBlock::default()
			.runtime_policy(
				&stack,
				&PackageBucket::test(),
				&AccessGrants::new(vec![
					AccessGrant::read_write(
						S3BucketBlock::ACCESS_KIND,
						"writable-bucket",
					),
					AccessGrant::read(
						DynamoTableBlock::ACCESS_KIND,
						"readable-table",
					),
				]),
				&[],
			)
			.unwrap();
		policy
			.as_str()
			.xpect_contains("WriteStores")
			.xpect_contains("s3:PutObject")
			.xpect_contains("arn:aws:s3:::writable-bucket/*")
			.xpect_contains("ReadTables")
			.xpect_contains("table/readable-table")
			// a read-only table never reaches the mutating actions
			.xnot()
			.xpect_contains("dynamodb:PutItem");
		// ..and the read-only statement stays the package bucket alone, never
		// widened by the writable one
		Value::parse_json(&policy).unwrap()["Statement"][0]["Resource"]
			.to_json_string()
			.as_str()
			.xnot()
			.xpect_contains("writable-bucket");
	}

	/// A resource kind this compute cannot lower FAILS the deploy naming it,
	/// which is what replaces the compile-time exhaustiveness the closed
	/// `AccessResource` enum promised and never delivered: every one of its
	/// readers had a `_ => None` arm, so a new kind was silently ungranted and
	/// the box served until the first request that touched it.
	#[beet_core::test]
	fn unknown_grant_kind_fails_the_deploy() {
		let (stack, deployment, _dir) = ResolvedStack::default_local();
		LightsailBlock::default()
			.runtime_policy(
				&stack,
				&PackageBucket::test(),
				&AccessGrants::new(vec![AccessGrant::read(
					"gcs_bucket",
					"some-bucket",
				)]),
				&[],
			)
			.unwrap_err()
			.to_string()
			.xpect_contains("`gcs_bucket`")
			.xpect_contains("no IAM lowering");
	}

	/// Every dynamodb arn takes its region from the STACK, the one place a
	/// region is answered, so a grant carries none of its own and the policy
	/// cannot disagree with the table the deploy created.
	#[beet_core::test]
	fn table_arns_take_the_stack_region() {
		let (stack, deployment, _dir) = ResolvedStack::default_local();
		let stack = stack.with_aws_region("eu-west-1");
		LightsailBlock::default()
			.runtime_policy(
				&stack,
				&PackageBucket::test(),
				&AccessGrants::new(Block::grants(
					&DynamoTableBlock::new("analytics"),
					&stack,
				)),
				&[],
			)
			.unwrap()
			.as_str()
			.xpect_contains("arn:aws:dynamodb:eu-west-1:*:table/");
	}

	/// A stack declaring no table grants no DynamoDB access at all, rather than
	/// a wildcard table arn.
	#[beet_core::test]
	fn no_declared_table_grants_no_dynamo() {
		build_json(&LightsailBlock::default())
			.as_str()
			.xnot()
			.xpect_contains("dynamodb:");
	}

	/// Declared dns providers emit `A` records at the static IP (proxied flag
	/// preserved), land in the Caddyfile as one site block, and switch the
	/// firewall to 80/443 in place of the runtime's port.
	#[cfg(feature = "cloudflare_dns")]
	#[beet_core::test]
	fn dns_emits_a_records_and_caddy_hostnames() {
		let block = LightsailBlock::default()
			.with_dns(DnsProvider::cloudflare("example.org").with_proxied(true))
			.with_dns(DnsProvider::cloudflare("app.example.org"));
		build_json(&block)
			.xpect_contains("cloudflare_dns_record")
			.xpect_contains("\"type\":\"A\"")
			.xpect_contains("\"proxied\":true")
			.xpect_contains("\"proxied\":false")
			.xpect_contains("\"from_port\":443")
			.xnot()
			.xpect_contains("\"from_port\":8337");
		let (script, _dir) = build_user_data(&block);
		script
			.as_str()
			// one site block per certificate source
			.xpect_contains("app.example.org, example.org {");
	}

	/// A rebuilt box restores the certificate store the last box saved, before
	/// Caddy starts, and the box may write that prefix alone.
	///
	/// REGRESSION: a rebuilt prod box needed a fresh Let's Encrypt issuance
	/// before the strict edge would talk to it. Its first attempts raced the
	/// firewall apply, a Let's Encrypt outage failed the rest, and the site sat
	/// at 525 for hours with the per-hostname validation budget spent. The
	/// certificate the previous box held was valid the whole time.
	#[cfg(feature = "cloudflare_dns")]
	#[beet_core::test]
	fn rebuild_restores_the_certificate_store() {
		let block = LightsailBlock::default()
			.with_dns(DnsProvider::cloudflare("example.org"));
		let (stack, _deployment, _stack_dir) = ResolvedStack::default_local();
		// the box's own machine bucket, never the package bucket
		let bucket = block.machine_bucket(&stack);
		let (script, _dir) = build_user_data(&block);
		let restore = format!(
			"aws s3 sync --no-progress \"s3://{bucket}/caddy/\" /var/lib/caddy/"
		);
		script
			.as_str()
			.xpect_contains(&restore)
			.xpect_contains(&format!(
				"ExecStart=/usr/bin/aws s3 sync --no-progress /var/lib/caddy/ s3://{bucket}/caddy/"
			))
			.xpect_contains("systemctl enable --now caddy-backup.timer");
		// restored before the terminator can start
		(script.find(&restore).unwrap()
			< script.find("systemctl enable caddy").unwrap())
		.xpect_true();
		// write access to the store prefix alone, never the releases
		build_json(&block)
			.xpect_contains(&format!(
				"arn:aws:s3:::{bucket}/caddy/*"
			))
			.xnot()
			.xpect_contains(&format!(
				"s3:PutObject\\\",\\\"s3:DeleteObject\\\"],\\\"Resource\\\":[\\\"arn:aws:s3:::{bucket}\\\""
			));
		// no hostnames, no store, no grant
		build_json(&LightsailBlock::default())
			.xnot()
			.xpect_contains("CertificateStore");
	}

	/// Caddy is enabled by cloud-init but STARTED by the release step, after
	/// the apply has opened the firewall.
	///
	/// REGRESSION: started at boot, it raced terraform's replacement of the
	/// ports resource on a rebuilt box, and each ACME attempt against a closed
	/// 80 was a failed validation against Let's Encrypt's per-hostname budget.
	#[cfg(feature = "cloudflare_dns")]
	#[beet_core::test]
	fn release_starts_the_tls_terminator() {
		let (stack, _deployment, _dir) = ResolvedStack::default_local();
		let block = LightsailBlock::default()
			.with_dns(DnsProvider::cloudflare("example.org"));
		build_user_data(&block)
			.0
			.as_str()
			.xpect_contains("systemctl enable caddy\n")
			.xnot()
			.xpect_contains("enable --now caddy\n");
		let poll = Duration::from_secs(5);
		block
			.release_script(&stack, &Cid::raw(b"my-release"), poll, poll)
			.as_str()
			.xpect_contains("tls_unit=caddy.service")
			.xpect_contains("systemctl start \"$tls_unit\"");
		// no hostnames, no terminator to start
		LightsailBlock::default()
			.release_script(&stack, &Cid::raw(b"my-release"), poll, poll)
			.as_str()
			.xpect_contains("tls_unit=\n");
	}

	/// The release pointer names the release, the cid it must hash to and its
	/// runtime's blob, in the one format the fetch script sources and the
	/// unit loads: a box boots exactly what the stage serves.
	#[beet_core::test]
	async fn the_pointer_names_the_release_and_its_runtime() {
		let served = ServedRelease::test().await;
		let pointer =
			LightsailBlock::default().release_pointer(&served).unwrap();
		let (_, blob) = served.runtime(Platform::LinuxX64, None).unwrap();
		pointer
			.as_str()
			.xpect_contains(&format!(
				"BEET_PACKAGE={}\n",
				LightsailBlock::env_value(&served.package_uri().to_string())
					.unwrap()
			))
			.xpect_contains(&format!(
				"BEET_PACKAGE_CID={}\n",
				served.record().cid
			))
			.xpect_contains(&format!(
				"{}=blobs/{}\n",
				LightsailBlock::RUNTIME_KEY_VAR,
				blob.cid
			));
	}

	/// A store uri holding `&` (an R2 package store's `?endpoint=..&region=
	/// auto&profile=..`) is single quoted: sourced bare, the `&` backgrounded
	/// the assignment, the launch saw no `BEET_PACKAGE` and the box crash
	/// looped looking for `main.bsx`. A plain value stays bare.
	#[beet_core::test]
	fn the_pointer_quotes_what_a_shell_would_split() {
		let uri = "at://did:web:localhost/app@1.0.0?pds=s3://app--dev--package?endpoint=https://acct.r2.cloudflarestorage.com&region=auto&profile=package";
		LightsailBlock::env_value(uri)
			.unwrap()
			.xpect_eq(format!("'{uri}'"));
		LightsailBlock::env_value("bafyreidc36mykkuomn4q47x")
			.unwrap()
			.xpect_eq("bafyreidc36mykkuomn4q47x");
		LightsailBlock::env_value("it's").unwrap_err();
	}

	/// A shell sources the quoted uri whole.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	fn a_shell_sources_the_pointer_whole() {
		let uri = "at://did:web:localhost/app@1.0.0?pds=s3://app--dev--package?endpoint=https://acct.r2.cloudflarestorage.com&region=auto&profile=package";
		let out = std::process::Command::new("sh")
			.arg("-c")
			.arg(format!(
				"BEET_PACKAGE={}; printf %s \"$BEET_PACKAGE\"",
				LightsailBlock::env_value(uri).unwrap()
			))
			.output()
			.unwrap();
		String::from_utf8(out.stdout).unwrap().xpect_eq(uri);
	}

	/// REGRESSION: Caddy is installed from the upstream static binary, never the
	/// cloudsmith rpm repo. Caddy publishes no `amzn` packages, but its repo
	/// script writes an `amzn/2023` baseurl with `skip_if_unavailable=1`, so
	/// `dnf install -y caddy` exited "No match for argument: caddy" and cloud-init
	/// carried on: the box booted serving the runtime on its own port with NOTHING on
	/// 80/443, and the deploy reported success while every hostname returned a
	/// Cloudflare 521. The install now writes its own unit and verifies the binary.
	#[cfg(feature = "cloudflare_dns")]
	#[beet_core::test]
	fn installs_caddy_from_static_release_not_rpm() {
		let (script, _dir) = build_user_data(
			&LightsailBlock::default()
				.with_dns(DnsProvider::cloudflare("example.org")),
		);
		script
			.as_str()
			.xpect_contains(&format!(
				"caddy_{}_linux_amd64.tar.gz",
				LightsailBlock::CADDY_VERSION
			))
			.xpect_contains("/usr/local/bin/caddy version || exit 1")
			.xpect_contains("/etc/systemd/system/caddy.service")
			.xnot()
			.xpect_contains("cloudsmith")
			.xnot()
			.xpect_contains("dnf install -y caddy");
	}

	/// REGRESSION: Amazon's preinstalled SSM agent is removed at boot. Nothing
	/// in beet uses it, and left running it logged ~100 `AccessDenied` a day
	/// into prod's journal. The step is guarded so an image without the package
	/// still boots, and runs last so a slow or failing `dnf` holds up nothing
	/// the box serves with.
	#[beet_core::test]
	fn removes_the_ssm_agent() {
		let (script, _dir) = build_user_data(&LightsailBlock::default());
		script
			.as_str()
			.xpect_contains("if rpm -q amazon-ssm-agent")
			.xpect_contains("systemctl disable --now amazon-ssm-agent || true")
			.xpect_contains("dnf remove -y amazon-ssm-agent ||");
		let position = |needle: &str| script.find(needle).unwrap();
		position("amazon-cloudwatch-agent-ctl")
			.xpect_less_than(position("if rpm -q amazon-ssm-agent"));
	}

	/// REGRESSION: the unit must write the port under the name the runtime
	/// reads. A hand-written name once drifted from it, so a deploy on a
	/// non-default port silently bound 8337 anyway. Rendering through
	/// `BootstrapConfig` makes that drift unrepresentable.
	#[beet_core::test]
	fn writes_the_port_name_the_runtime_reads() {
		let (script, _dir) =
			build_user_data(&LightsailBlock::default().with_runtime_port(9001));
		script
			.as_str()
			.xpect_contains("Environment=BEET_PORT=9001")
			.xpect_contains("Environment=BEET_HOST=0.0.0.0");
	}

	/// Boot selection rides the launch `exec` as validated argv, with the boot
	/// route trailing every flag; ambient service config rides the unit's
	/// `Environment=` lines. The deployed stage is a platform binding: it flows
	/// from the stack, not the authored bootstrap.
	#[beet_core::test]
	fn splits_exec_and_env_channels() {
		let (stack, deployment, _dir) = ResolvedStack::default_local();
		let stack = stack.with_stage(StageName::parse("staging").unwrap());
		let script = LightsailBlock::default()
			.with_bootstrap(BootstrapConfig {
				server: Some(ServerFilter::new("http")),
				..default()
			})
			.with_exec_route("serve")
			.build_user_data(
				&stack,
				&PackageBucket::test(),
				&MachineRefs::test(),
			)
			.unwrap();
		script
			.as_str()
			.xpect_contains("exec /opt/beet-infra/app --server=http serve")
			// the unit runs the launcher, which resolves the release per start
			.xpect_contains("ExecStart=/usr/local/bin/beet-infra-run")
			.xpect_contains("Environment=BEET_STAGE=staging")
			// the release rides the pointer, never the unit
			.xnot()
			.xpect_contains("Environment=BEET_PACKAGE");
	}

	/// No boot route renders the bare invocation, ie an entry whose root boots
	/// its servers directly.
	#[beet_core::test]
	fn no_exec_route_renders_the_bare_invocation() {
		let (stack, deployment, _dir) = ResolvedStack::default_local();
		LightsailBlock::default()
			.with_bootstrap(BootstrapConfig {
				server: Some(ServerFilter::new("http")),
				..default()
			})
			.build_user_data(
				&stack,
				&PackageBucket::test(),
				&MachineRefs::test(),
			)
			.unwrap()
			.as_str()
			.xpect_contains("exec /opt/beet-infra/app --server=http\n");
	}

	/// A token that cannot be rendered into a systemd `ExecStart` is a loud error
	/// rather than a corrupted unit file: the old space-join caveat, enforced.
	#[beet_core::test]
	fn rejects_unencodable_exec_args() {
		let (stack, deployment, _dir) = ResolvedStack::default_local();
		LightsailBlock::default()
			.with_bootstrap(BootstrapConfig {
				path: Some("/my page".into()),
				..default()
			})
			.build_user_data(
				&stack,
				&PackageBucket::test(),
				&MachineRefs::test(),
			)
			.unwrap_err()
			.to_string()
			.xpect_contains("cannot be rendered");
	}

	// drives the native tofu Project, so it cannot compile for wasm
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn validate() {
		let (scope, _dir) = render_block(&LightsailBlock::default());
		StateEncryption::ensure_test_passphrase();
		scope
			.resolve_project()
			.await
			.unwrap()
			.validate_offline()
			.await
			.unwrap();
	}
}
