use beet_core::prelude::*;

/// A part of an environment's declaration several environments include, ie
/// the `rust` toolchain a sandbox here and a container in the cloud both
/// need. An environment includes every fragment beneath it.
#[derive(Debug, Clone, Default, Component, Reflect)]
#[reflect(Component, Default)]
pub struct Fragment {
	/// Names the fragment.
	pub name: SmolStr,
	/// Tools that must answer inside.
	pub tools: Vec<Tool>,
	/// Device nodes passed in, ie a board's serial port `/dev/ttyACM0`.
	pub devices: Vec<AbsPath>,
	/// The image recipe a built engine runs, a Containerfile.
	pub containerfile: Option<String>,
}

/// [`Fragment::rust`] as markup.
#[template]
pub fn RustFragment() -> impl Bundle { Fragment::rust() }

/// [`Fragment::infra`] as markup.
#[template]
pub fn InfraFragment() -> impl Bundle { Fragment::infra() }

/// [`Fragment::gateway`] as markup.
#[template]
pub fn GatewayFragment() -> impl Bundle { Fragment::gateway() }

/// A tool that must be present, proven by a probe exiting zero inside.
/// Its name opens with the program it is, ie `rustc 1.102.0-nightly`.
#[derive(Debug, Clone, Reflect)]
pub struct Tool {
	/// Names the tool in a refusal.
	pub name: SmolStr,
	/// The program and arguments that answer when it is present.
	pub probe: Vec<SmolStr>,
}

impl Fragment {
	/// The `rust` fragment: the nightly every runner builds beet with, and a C
	/// compiler for the crates that build one (`ring`, `rquickjs-sys`).
	pub fn rust() -> Self {
		Self {
			name: "rust".into(),
			tools: vec![
				Tool::new("cargo", ["cargo", "--version"]),
				Tool::new("rustc 1.102.0-nightly (3ef0c22cd)", [
					"sh",
					"-c",
					"rustc -V | grep -q 3ef0c22cd",
				]),
				Tool::new("cc", ["cc", "--version"]),
				Tool::new("git", ["git", "--version"]),
			],
			devices: Vec::new(),
			containerfile: include_str!("rust.Containerfile")
				.to_string()
				.xsome(),
		}
	}

	/// The `infra` fragment: what `beet_infra`'s suite drives beside cargo,
	/// opentofu, an ssh server, and zig under `cargo-zigbuild`.
	pub fn infra() -> Self {
		Self {
			name: "infra".into(),
			tools: vec![
				Tool::new("tofu", ["tofu", "version"]),
				Tool::new("sshd", ["sh", "-c", "command -v sshd"]),
				Tool::new("zig", ["zig", "version"]),
				Tool::new("cargo-zigbuild", ["cargo-zigbuild", "--version"]),
			],
			devices: Vec::new(),
			containerfile: include_str!("infra.Containerfile")
				.to_string()
				.xsome(),
		}
	}

	/// The `gateway` fragment: a client that speaks to the gateway's socket.
	pub fn gateway() -> Self {
		Self {
			name: "gateway".into(),
			tools: vec![Tool::new("socat", ["socat", "-V"])],
			devices: Vec::new(),
			containerfile: "RUN apt-get update \\\n\t&& apt-get install -y --no-install-recommends socat \\\n\t&& rm -rf /var/lib/apt/lists/*"
				.to_string()
				.xsome(),
		}
	}

	/// A fragment passing `devices` in, probing nothing.
	pub fn devices(
		name: impl Into<SmolStr>,
		devices: impl IntoIterator<Item = AbsPath>,
	) -> Self {
		Self {
			name: name.into(),
			devices: devices.into_iter().collect(),
			..default()
		}
	}

	/// The image recipe `fragments` compose in order, `None` when none names
	/// one.
	pub fn compose(fragments: &[Fragment]) -> Option<String> {
		let recipes = fragments
			.iter()
			.filter_map(|fragment| fragment.containerfile.as_deref())
			.collect::<Vec<_>>();
		match recipes.is_empty() {
			true => None,
			false => recipes.join("\n").xsome(),
		}
	}

	/// The digest of the recipe `fragments` compose, naming the userland a
	/// built engine runs, so a changed fragment builds a new image and an
	/// unchanged one reuses it.
	pub fn digest(fragments: &[Fragment]) -> String {
		let recipe = Self::compose(fragments).unwrap_or_default();
		format!("{:016x}", digest_ext::stable_u64(recipe.as_bytes()))
	}

	/// The image tag a built engine runs `fragments` as, versioned by their
	/// [`digest`](Self::digest).
	pub fn image_tag(name: &str, fragments: &[Fragment]) -> String {
		format!("localhost/beet-env-{name}:{}", Self::digest(fragments))
	}
}

impl Tool {
	/// A tool proven present by `probe` exiting zero.
	pub fn new(
		name: impl Into<SmolStr>,
		probe: impl IntoIterator<Item = impl Into<SmolStr>>,
	) -> Self {
		Self {
			name: name.into(),
			probe: probe.into_iter().map(Into::into).collect(),
		}
	}

	/// The program the tool is, the first word of its name.
	pub fn program(&self) -> &str {
		self.name.split(' ').next().unwrap_or_default()
	}

	/// The probe as a process.
	pub fn probe_process(&self) -> ChildProcess {
		ChildProcess::new(self.probe[0].clone())
			.with_args(self.probe[1..].iter().cloned())
	}
}
