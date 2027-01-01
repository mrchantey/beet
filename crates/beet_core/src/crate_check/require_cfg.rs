//! `<RequireCfg>`: the cfg condition asserted rather than applied.

use crate::prelude::*;

/// Declares a cfg condition the running binary must satisfy for this document
/// to work at all, failing the load when it does not.
///
/// ```html
/// <RequireCfg cfg="feature:infra && feature:extra"/>
/// ```
///
/// The condition is a plain string attribute, matching `bx:cfg`. Compiling
/// hoists every requirement into the scene's meta and the union of a load
/// set's members into [`LoadSet::requires`], so a runtime refuses the set
/// before fetching any of it ([`assert_all`](Self::assert_all)). That matters:
/// a requirement has to be able to fire for a document whose tree cannot
/// build at all in this binary, which is exactly the case it is there to
/// report.
///
/// The third consumer of the one condition grammar, and the only one that
/// refuses rather than adapts. The other two are `bx:cfg`, which excludes a
/// branch whose condition is false, and [`CfgExcluded`], the tombstone it
/// leaves behind. Use this where there is no sensible reduced document: an
/// entry whose whole purpose is the thing that is missing.
///
/// Prefer `bx:cfg` wherever the document CAN still do something useful without
/// the branch. A refusal is right only when it cannot.
///
/// Reporting goes through [`BuildCondition::explain`], which walks a false
/// condition without short-circuiting, so a rebuild fixes everything the error
/// named rather than revealing the next missing item one run at a time.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Component, Reflect, LexiconDef,
)]
#[reflect(Component, Default, LexiconDef)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize, SceneMeta))]
pub struct RequireCfg {
	/// The condition source, ie `feature:infra && feature:extra`.
	pub cfg: SmolStr,
}

impl RequireCfg {
	/// Require `condition`, the code counterpart of the markup tag.
	pub fn new(condition: impl Into<SmolStr>) -> Self {
		Self {
			cfg: condition.into(),
		}
	}

	/// Each condition that must hold, the top level `&&` flattened and every
	/// member as it parses back beside others: what two requirements are
	/// compared by.
	pub fn members(&self) -> Result<alloc::collections::BTreeSet<String>> {
		match BuildCondition::parse(&self.cfg)? {
			BuildCondition::All(all) => all
				.iter()
				.map(|member| match member {
					BuildCondition::Any(_) => format!("({member})"),
					_ => member.to_string(),
				})
				.collect::<alloc::collections::BTreeSet<_>>(),
			any @ BuildCondition::Any(_) => [format!("({any})")].into(),
			other => [other.to_string()].into(),
		}
		.xok()
	}

	/// One requirement holding exactly when every one of `conditions` does,
	/// `None` for none: each parsed, its top level `&&` flattened, and the
	/// members deduplicated and sorted, so the union is the same whatever
	/// order the conditions came in.
	pub fn union<'a>(
		conditions: impl IntoIterator<Item = &'a str>,
	) -> Result<Option<Self>> {
		let mut members = alloc::collections::BTreeSet::new();
		for condition in conditions {
			members.extend(Self::new(condition).members()?);
		}
		match members.is_empty() {
			true => None,
			false => Some(Self::new(
				members.into_iter().collect::<Vec<_>>().join(" && "),
			)),
		}
		.xok()
	}

	/// Assert every one of `requirements` holds for this build, before anything
	/// builds: the loader runs it over a load set's requirement before fetching
	/// a body, so an unmet requirement refuses the load outright, rather than
	/// reporting while the rest of the tree builds and its `CallOnReady`
	/// actions run in a binary that cannot support them. Errors naming every
	/// unmet requirement at once.
	pub fn assert_all<'a>(
		world: &mut World,
		requirements: impl IntoIterator<Item = &'a RequireCfg>,
	) -> Result {
		let mut reports = Vec::new();
		for requirement in requirements {
			if let Some(report) = requirement.report(world)? {
				reports.push(report);
			}
		}
		if reports.is_empty() {
			return Ok(());
		}
		bevybail!("{}", reports.join("\n"))
	}

	/// What this binary is missing to satisfy the requirement, or `None` when it
	/// holds: the condition and every unmet atom, since
	/// [`BuildCondition::explain`] walks without short-circuiting.
	fn report(&self, world: &mut World) -> Result<Option<String>> {
		let registrations =
			world.with_state::<Query<&CrateRegistration>, _>(|query| {
				query.iter().cloned().collect::<Vec<_>>()
			});
		let failures = self.unmet_in(world, &registrations)?;
		if failures.is_empty() {
			return Ok(None);
		}
		// the command that builds it, where features of this binary's own are
		// all it lacks
		let rebuild = registrations
			.iter()
			.find(|registration| registration.skip_prefix())
			.and_then(|registration| {
				failures
					.iter()
					.map(|failure| {
						failure
							.strip_prefix("feature:")
							.filter(|feature| !feature.contains('/'))
							.map(SmolStr::new)
					})
					.collect::<Option<Vec<_>>>()
					.map(|features| registration.cargo_install(&features))
			})
			.map(|command| format!(", ie `{command}`"))
			.unwrap_or_default();
		format!(
			"this binary does not satisfy `<RequireCfg cfg=\"{}\"/>`, unmet:\n  {}\n\
			rebuild with what it names{rebuild}",
			self.cfg,
			failures.join("\n  ")
		)
		.xsome()
		.xok()
	}
}

impl RequireCfg {
	/// Every atom of the condition `registrations` leave unmet, empty when it
	/// holds: how a binary that is not this one, a declared [`Runtime`], is
	/// checked, each atom resolving against `registrations` alone.
	pub fn unmet(
		&self,
		registrations: &[CrateRegistration],
	) -> Result<Vec<String>> {
		let mut world = World::new();
		self.unmet_in(&mut world, registrations)
	}

	/// Every unmet atom, the condition read through `world`'s
	/// [`BsxConditions`] against `registrations`.
	fn unmet_in(
		&self,
		world: &mut World,
		registrations: &[CrateRegistration],
	) -> Result<Vec<String>> {
		let condition = BuildCondition::parse(&self.cfg)?;
		let conditions =
			world.get_resource_or_init::<BsxConditions>().clone_seam();
		let cx = ConditionCx {
			world,
			registrations,
		};
		condition.explain(&conditions, &cx)
	}
}

/// A document's requirements union onto its scene, so a runtime checks a load
/// set's before fetching any body.
#[cfg(feature = "serde")]
impl SceneMeta for RequireCfg {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		let own = cx.get::<Self>()?.cfg.clone();
		let error = |err| cx.error(err);
		let union = {
			let existing = cx
				.world
				.entity(cx.meta)
				.get::<Self>()
				.map(|require| require.cfg.clone());
			Self::union(
				existing.iter().map(SmolStr::as_str).chain([own.as_str()]),
			)
			.map_err(error)?
		};
		if let Some(union) = union {
			cx.insert_meta(union);
		}
		Ok(())
	}
}

/// Registers the cfg-requirement components, so an entry's `<RequireCfg/>`
/// hoists into the load set the loader checks this build against, and a
/// `bx:cfg` tombstone is spawnable. Always on via `BeetPlugins`.
#[derive(Default)]
pub struct CrateCheckPlugin;

impl Plugin for CrateCheckPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<CrateRegistration>()
			.register_type::<RequireCfg>()
			.register_type::<CfgExcluded>();
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// A world whose primary registration compiles `sockets` at `0.0.9`, plus a
	/// named crate, the shape a requirement is checked against.
	fn world() -> World {
		let mut world = World::new();
		world.init_resource::<BsxConditions>();
		world.spawn(
			CrateRegistration::new(
				"beet-cli",
				Version::parse("0.0.9").unwrap(),
			)
			.with_feature("sockets")
			.with_skip_prefix(),
		);
		world.spawn(
			CrateRegistration::new(
				"beet_esp",
				Version::parse("0.5.3").unwrap(),
			)
			.with_feature("alvik"),
		);
		world
	}

	/// Every requirement the retired `<CrateCheck features versions>` could
	/// express, now as one condition: unprefixed and `crate/feature` features,
	/// unprefixed and `crate@version` versions.
	#[crate::test]
	fn covers_the_feature_and_version_vocabulary() {
		let world = world();
		let registrations = [
			CrateRegistration::new(
				"beet-cli",
				Version::parse("0.0.9").unwrap(),
			)
			.with_feature("sockets")
			.with_skip_prefix(),
			CrateRegistration::new(
				"beet_esp",
				Version::parse("0.5.3").unwrap(),
			)
			.with_feature("alvik"),
		];
		let conditions = world.resource::<BsxConditions>();
		let cx = ConditionCx {
			world: &world,
			registrations: &registrations,
		};
		let holds = |source: &str| {
			BuildCondition::parse(source)
				.unwrap()
				.evaluate(conditions, &cx)
				.unwrap()
		};
		holds("feature:sockets").xpect_true();
		holds("feature:beet_esp/alvik").xpect_true();
		holds("version:0.0.9").xpect_true();
		holds("version:beet_esp@0.5.3").xpect_true();
		// a newer compiled version satisfies a minimum
		holds("version:0.0.1").xpect_true();
		// ..and the misses
		holds("feature:winit").xpect_false();
		holds("feature:beet_esp/other").xpect_false();
		holds("feature:nosuchcrate/alvik").xpect_false();
		holds("version:9.0.0").xpect_false();
		holds("version:beet_esp@9.0.0").xpect_false();
	}

	/// The pre-build assertion refuses with every unmet requirement named, and
	/// passes a satisfied set.
	#[crate::test]
	fn assert_all_names_every_unmet() {
		let mut world = world();
		RequireCfg::assert_all(&mut world, &[RequireCfg::new(
			"feature:sockets",
		)])
		.unwrap();
		RequireCfg::assert_all(&mut world, &[
			RequireCfg::new("feature:sockets"),
			RequireCfg::new("feature:winit"),
			RequireCfg::new("version:9.0.0"),
		])
		.unwrap_err()
		.to_string()
		.xpect_contains("feature:winit")
		.xpect_contains("version:9.0.0")
		.xnot()
		.xpect_contains("feature:sockets\"");
	}

	/// The command that would satisfy a requirement is given where features of
	/// the binary's own are all it lacks.
	#[crate::test]
	fn names_the_rebuild() {
		let mut world = world();
		let mut refusal = |cfg: &str| {
			RequireCfg::assert_all(&mut world, &[RequireCfg::new(cfg)])
				.unwrap_err()
				.to_string()
		};
		refusal("feature:winit").xpect_contains(
			"rebuild with what it names, ie `cargo install --locked beet-cli --features=sockets,winit`",
		);
		refusal("feature:winit && version:9.0.0")
			.xnot()
			.xpect_contains("cargo install");
	}
}
