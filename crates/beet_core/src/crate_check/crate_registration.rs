use crate::prelude::*;

/// The compiled-in surface of a crate: its version and enabled cargo features.
///
/// Spawned once per participating crate, usually via [`crate_registration!`]
/// in the crate's primary plugin, so a `feature:`/`version:` cfg atom can ask
/// what this binary was actually built with. Inserted, the lexicon it
/// declares enters the world's [`DefIds`], naming the crate's types.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = DefIds::on_registration)]
pub struct CrateRegistration {
	/// The crate name as compiled, ie `CARGO_PKG_NAME`.
	crate_name: SmolStr,
	/// The primary registration: an unprefixed requirement (`feature:infra`
	/// rather than `feature:beet_esp/alvik`) resolves here. Only the binary
	/// crate (`beet-cli`) sets this.
	skip_prefix: bool,
	/// The compiled crate version, ie `CARGO_PKG_VERSION`.
	version: Version,
	/// The cargo features the crate was compiled with.
	features: HashSet<SmolStr>,
	/// Every feature of the crate's manifest, `default` included, and the
	/// features of the same crate each enables, so a build of this crate at
	/// other features is known without building it
	/// ([`built_with`](Self::built_with)). Empty where nothing set it.
	graph: HashMap<SmolStr, Vec<SmolStr>>,
	/// The lexicon authority its manifest declares, the one its types are
	/// named under in place of `org.beet.vnd.<crate>`.
	lexicon: Option<SmolStr>,
	/// What a document can name only where a feature is on, a line for each
	/// feature, ie `factory AgentSession Runners`, so a name this build lacks
	/// is told from a misspelled one ([`left_out`](Self::left_out)).
	names: SmolStr,
}

impl CrateRegistration {
	/// A registration with no features, usually via [`crate_registration!`].
	pub fn new(crate_name: impl Into<SmolStr>, version: Version) -> Self {
		Self {
			crate_name: crate_name.into(),
			skip_prefix: false,
			version,
			features: HashSet::default(),
			graph: HashMap::default(),
			lexicon: None,
			names: SmolStr::default(),
		}
	}

	/// Record the crate's feature graph, usually via [`crate_registration!`].
	pub fn with_graph(mut self, graph: &[(&str, &[&str])]) -> Self {
		self.graph = graph
			.iter()
			.map(|(feature, enables)| {
				(
					SmolStr::new(feature),
					enables.iter().map(SmolStr::new).collect(),
				)
			})
			.collect();
		self
	}

	/// The registration a build of this crate at exactly `features` would
	/// spawn, default features off: each feature with every feature of the
	/// crate it enables, at this version, primary as this one is. How a
	/// declared [`Runtime`] is known before it is built.
	///
	/// ## Errors
	/// Errors naming a feature the crate's manifest does not declare, or when
	/// this registration carries no graph to expand through.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let registration = CrateRegistration::new("app", Version::parse("0.1.0").unwrap())
	/// 	.with_graph(&[("web", &["scene"]), ("scene", &[]), ("tui", &[])]);
	/// let built = registration.built_with(&["web".into()]).unwrap();
	/// built.has_feature("scene").xpect_true();
	/// built.has_feature("tui").xpect_false();
	/// ```
	pub fn built_with(&self, features: &[SmolStr]) -> Result<Self> {
		if self.graph.is_empty() {
			bevybail!(
				"`{}` registers no feature graph, so no build of it at other \
				 features can be known: register it with `crate_registration!`",
				self.crate_name
			);
		}
		let mut enabled = HashSet::<SmolStr>::default();
		let mut pending = features.to_vec();
		while let Some(feature) = pending.pop() {
			let Some(enables) = self.graph.get(&feature) else {
				let mut known =
					self.graph.keys().map(SmolStr::as_str).collect::<Vec<_>>();
				known.sort();
				bevybail!(
					"`{}` declares no feature `{feature}`, only {}",
					self.crate_name,
					known.join(", ")
				);
			};
			if enabled.insert(feature.clone()) {
				pending.extend(enables.iter().cloned());
			}
		}
		// `default` names a set, never a feature a requirement asks for
		enabled.remove("default");
		Self {
			crate_name: self.crate_name.clone(),
			skip_prefix: self.skip_prefix,
			version: self.version.clone(),
			features: enabled,
			graph: self.graph.clone(),
			lexicon: self.lexicon.clone(),
			names: self.names.clone(),
		}
		.xok()
	}

	/// Whether this build has every feature its crate has by default: a whole
	/// one, where a small runtime (`--no-default-features`) leaves some out on
	/// purpose. `false` where the crate's features are unknown.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let small = CrateRegistration::new("app", Version::parse("0.1.0").unwrap())
	/// 	.with_graph(&[("default", &["scene"]), ("scene", &[]), ("tui", &[])])
	/// 	.with_feature("tui");
	/// small.has_default_features().xpect_false();
	/// small.with_feature("scene").has_default_features().xpect_true();
	/// ```
	pub fn has_default_features(&self) -> bool {
		self.built_with(&["default".into()])
			.is_ok_and(|default| default.features.is_subset(&self.features))
	}

	/// The world's primary registration, the binary's own, `None` where the
	/// binary spawned none.
	pub fn primary(world: &mut World) -> Option<Self> {
		world
			.query::<&Self>()
			.iter(world)
			.find(|registration| registration.skip_prefix)
			.cloned()
	}

	/// Record `feature` as compiled in, usually via [`crate_registration!`].
	pub fn with_feature(mut self, feature: impl Into<SmolStr>) -> Self {
		self.features.insert(feature.into());
		self
	}

	/// Mark this as the primary registration, resolving unprefixed requirements.
	/// Only the binary crate (`beet-cli`) may set this.
	#[doc(hidden)]
	pub fn with_skip_prefix(mut self) -> Self {
		self.skip_prefix = true;
		self
	}

	/// This registration naming its types under `lexicon` when its
	/// manifest declares one, see [`crate_lexicon!`].
	pub fn with_lexicon(mut self, lexicon: Option<&str>) -> Self {
		self.lexicon = lexicon.map(SmolStr::new);
		self
	}

	/// This registration knowing what a document can name only where a
	/// feature is on, a line for each feature, then its names.
	pub fn with_names(mut self, names: impl Into<SmolStr>) -> Self {
		self.names = names.into();
		self
	}

	/// What a document can name in another build of this crate and not in this
	/// one, each name after the feature that has it.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// CrateRegistration::new("app", Version::parse("0.1.0").unwrap())
	/// 	.with_names("web Page Link\ntui Terminal")
	/// 	.with_feature("web")
	/// 	.left_out()
	/// 	.collect::<Vec<_>>()
	/// 	.xpect_eq(vec![("tui", "Terminal")]);
	/// ```
	pub fn left_out(&self) -> impl Iterator<Item = (&str, &str)> {
		self.names
			.lines()
			.filter_map(|line| line.split_once(' '))
			.filter(|(feature, _)| !self.has_feature(feature))
			.flat_map(|(feature, names)| {
				names.split(' ').map(move |name| (feature, name))
			})
	}

	/// The command installing this crate with `features` beside those this
	/// build has, naming none that another brings.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// CrateRegistration::new("app", Version::parse("0.1.0").unwrap())
	/// 	.with_graph(&[
	/// 		("default", &["scene"]),
	/// 		("scene", &[]),
	/// 		("net", &[]),
	/// 		("web", &["net"]),
	/// 		("tui", &[]),
	/// 	])
	/// 	.with_feature("scene")
	/// 	.with_feature("net")
	/// 	.with_feature("web")
	/// 	.cargo_install(&["tui".into()])
	/// 	.xpect_eq("cargo install --locked app --features=tui,web");
	/// ```
	pub fn cargo_install(&self, features: &[SmolStr]) -> String {
		let brought_by = |feature: &SmolStr| {
			self.built_with(core::slice::from_ref(feature))
				.map(|build| build.features)
				.unwrap_or_default()
		};
		// a small build is installed as small
		let (flag, default) = match self.has_default_features() {
			true => ("", brought_by(&"default".into())),
			false if self.graph.is_empty() => ("", HashSet::default()),
			false => (" --no-default-features", HashSet::default()),
		};
		let wanted = self
			.features
			.iter()
			.chain(features)
			.filter(|feature| !default.contains(*feature))
			.collect::<HashSet<_>>();
		let mut named = wanted
			.iter()
			.filter(|feature| {
				!wanted.iter().any(|other| {
					other != *feature && brought_by(other).contains(**feature)
				})
			})
			.map(|feature| feature.as_str())
			.collect::<Vec<_>>();
		named.sort();
		format!(
			"cargo install --locked {}{flag} --features={}",
			self.crate_name,
			named.join(",")
		)
	}

	/// The lexicon authority the crate's manifest declares.
	pub fn lexicon(&self) -> Option<&str> { self.lexicon.as_deref() }

	/// The crate name as compiled.
	pub fn crate_name(&self) -> &str { &self.crate_name }

	/// Whether this is the primary registration.
	pub fn skip_prefix(&self) -> bool { self.skip_prefix }

	/// The compiled crate version.
	pub fn version(&self) -> &Version { &self.version }

	/// Whether `feature` was compiled in.
	pub fn has_feature(&self, feature: &str) -> bool {
		self.features.contains(feature)
	}

	/// The features compiled in, sorted.
	pub fn features(&self) -> Vec<SmolStr> {
		let mut features = self.features.iter().cloned().collect::<Vec<_>>();
		features.sort();
		features
	}

	/// The `cargo run` that builds this crate at these features and runs it,
	/// for a `program` cargo built into `workspace`'s `target` directory: its
	/// path names whichever build wrote it last, this names the build. `None`
	/// for a program installed anywhere else.
	///
	/// The arguments end in `--`, so the program's own follow.
	#[cfg(feature = "std")]
	pub fn cargo_run(
		&self,
		workspace: &AbsPath,
		program: &AbsPath,
	) -> Option<Vec<SmolStr>> {
		// `<profile>/<binary>`, deeper is a cross build or a test binary
		let relative = program.strip_prefix(&workspace.join("target"))?;
		let (profile, binary) = relative.as_str().split_once('/')?;
		if binary.contains('/') {
			return None;
		}
		let mut args = ["cargo", "run", "-p", self.crate_name()]
			.map(SmolStr::from)
			.to_vec();
		match profile {
			"debug" => {}
			profile => args.push(format!("--profile={profile}").into()),
		}
		let mut features = self
			.features
			.iter()
			.map(SmolStr::as_str)
			.collect::<Vec<_>>();
		features.sort();
		if !features.is_empty() {
			args.push(format!("--features={}", features.join(",")).into());
		}
		args.push("--".into());
		Some(args)
	}

	/// Whether a `feature:` requirement item holds across `registrations`, ie
	/// `infra` (the primary crate) or `beet_esp/alvik` (a named one).
	///
	/// The ONE feature-requirement grammar. A `bx:cfg` atom and a
	/// `<RequireCfg>` assertion both come through here, so there is no second
	/// spelling to keep in step.
	pub fn has_feature_item(registrations: &[Self], item: &str) -> bool {
		let (crate_name, feature) = match item.split_once('/') {
			Some((crate_name, feature)) => (Some(crate_name), feature),
			None => (None, item),
		};
		Self::resolve(registrations, crate_name)
			.is_some_and(|registration| registration.has_feature(feature))
	}

	/// Whether a `version:` requirement item holds across `registrations`, ie
	/// `0.0.9` (the primary crate) or `beet_esp@0.5.9` (a named one). The
	/// comparison is a minimum by semver precedence, so a newer compiled
	/// version satisfies it and a prerelease of it does not.
	pub fn meets_version_item(
		registrations: &[Self],
		item: &str,
	) -> Result<bool> {
		let (crate_name, version) = match item.split_once('@') {
			Some((crate_name, version)) => (Some(crate_name), version),
			None => (None, item),
		};
		let minimum = Version::parse(version)?;
		Self::resolve(registrations, crate_name)
			.is_some_and(|registration| registration.version() >= &minimum)
			.xok()
	}

	/// The registration for `crate_name`, or the primary one when unprefixed.
	fn resolve<'a>(
		registrations: &'a [Self],
		crate_name: Option<&str>,
	) -> Option<&'a Self> {
		registrations.iter().find(|registration| match crate_name {
			Some(name) => registration.crate_name() == name,
			None => registration.skip_prefix(),
		})
	}
}

/// Builds a [`CrateRegistration`] for the calling crate from compile-time
/// cargo env vars, recording every feature of its manifest enabled in this
/// build ([`enabled_features!`](crate::prelude::enabled_features)) and its
/// feature graph ([`feature_graph!`](crate::prelude::feature_graph)).
///
/// ```
/// # use beet_core::prelude::*;
/// let registration = crate_registration!();
/// registration.has_feature("std").xpect_true();
/// ```
#[macro_export]
macro_rules! crate_registration {
	() => {
		$crate::enabled_features!().iter().fold(
			$crate::prelude::CrateRegistration::new(
				env!("CARGO_PKG_NAME"),
				$crate::prelude::Version::parse(env!("CARGO_PKG_VERSION"))
					.expect("cargo versions are semver"),
			)
			.with_graph($crate::feature_graph!())
			.with_lexicon($crate::crate_lexicon!()),
			|registration, feature| registration.with_feature(*feature),
		)
	};
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn records_enabled_features_only() {
		let registration = crate_registration!();
		registration.crate_name().xpect_eq("beet_core");
		registration
			.version()
			.to_string()
			.xpect_eq(env!("CARGO_PKG_VERSION"));
		// whatever set the suite runs under, recorded exactly as compiled
		registration.has_feature("std").xpect_true();
		registration
			.has_feature("embedded")
			.xpect_eq(cfg!(feature = "embedded"));
		registration.has_feature("default").xpect_false();
	}

	/// A program in the workspace's `target` is named by its build, any other
	/// by its path.
	#[crate::test]
	fn names_its_cargo_run() {
		let registration = CrateRegistration::new(
			"beet-cli",
			Version::parse("0.0.1").unwrap(),
		)
		.with_feature("infra")
		.with_feature("extra");
		let workspace = AbsPath::new_unchecked("/beet");
		let run = |program: &str| {
			registration
				.cargo_run(&workspace, &AbsPath::new_unchecked(program))
				.map(|args| args.join(" "))
		};
		run("/beet/target/debug/beet")
			.unwrap()
			.xpect_eq("cargo run -p beet-cli --features=extra,infra --");
		run("/beet/target/release/beet").unwrap().xpect_eq(
			"cargo run -p beet-cli --profile=release --features=extra,infra --",
		);
		run("/beet/target/debug/deps/beet").xpect_none();
		run("/usr/bin/beet").xpect_none();
	}
}
