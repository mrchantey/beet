//! [`Goal`]: a goal's state as its document's frontmatter declares it, and
//! [`Goals`], every goal a package holds, which answers what is ready.
use crate::prelude::*;
use beet_scene::prelude::*;

/// Where a goal's work stands, declared by the `[Goal]` table of its
/// document's frontmatter:
///
/// ```toml
/// [Goal]
/// parent = "software-factory"
/// phase = "2"
/// verb = "build"
/// runner = "r7"
/// machine = "rainbow-cat"
/// repositories = ["beet"]
/// waits = ["software-factory 3.15"]
/// merged = ["1", "1.1"]
/// ```
///
/// Its [`PlanState`] is its folder's and never a field, so the two cannot
/// disagree.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	serde::Serialize,
	serde::Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Frontmatter)]
pub struct Goal {
	/// The goal holding this one, by name.
	pub parent: Option<SmolStr>,
	/// The phase in hand, or next where none is, ie `3.15`.
	pub phase: Option<SmolStr>,
	/// What the phase does, ie `build`, `investigate` or `settle`.
	pub verb: Option<SmolStr>,
	/// The runner holding the goal, ie `r7`.
	pub runner: Option<SmolStr>,
	/// The machine its runner is on, ie `rainbow-cat`.
	pub machine: Option<SmolStr>,
	/// The repositories the phase works in, ie `beet`, the factory's own
	/// aside.
	pub repositories: Vec<SmolStr>,
	/// What the phase waits on, each a goal and its phase, ie
	/// `software-factory 3.15`, a goal alone for the whole of it, or
	/// [`operator`](Self::OPERATOR). Empty where it waits on nothing, and
	/// `None` where nobody has said, which is never ready.
	pub waits: Option<Vec<SmolStr>>,
	/// The decisions awaiting the operator.
	pub decisions: Vec<SmolStr>,
	/// The chores only the operator can do.
	pub chores: Vec<SmolStr>,
	/// Every phase merged, in the order they merged.
	pub merged: Vec<SmolStr>,
}

impl Goal {
	/// The wait on the operator's own hands, ie at a device, which no merge
	/// meets.
	pub const OPERATOR: &'static str = "operator";
}

/// Reads the [`Goal`] a document's text declares, for a goal on disk that no
/// package holds.
#[derive(Clone)]
pub struct GoalReader(DocParsers);

impl FromWorld for GoalReader {
	fn from_world(world: &mut World) -> Self { Self(DocParsers::of(world)) }
}

impl GoalReader {
	/// The goal `text` declares, one with nothing known of it where it
	/// declares none.
	///
	/// ## Errors
	/// Errors where its frontmatter does not read.
	pub fn read(&self, text: &str) -> Result<Goal> {
		match FrontmatterBlock::extract(text)? {
			Some(frontmatter) => {
				frontmatter.get::<Goal>(&self.0)?.unwrap_or_default().xok()
			}
			None => Goal::default().xok(),
		}
	}
}

/// One mistake in a goal's document, read after the goal's name, ie `` chat waits
/// on `elsewhere`, a goal the factory does not hold ``.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GoalFault {
	/// Its document does not read, ie its frontmatter names an unknown field.
	#[error("does not read: {reason}")]
	Unread {
		/// What refused it.
		reason: SmolStr,
	},
	/// A wait is not written as one.
	#[error(
		"waits on `{wait}`, which is no wait, a goal and its phase, ie `software-factory 3.15`"
	)]
	NoWait {
		/// The wait as written.
		wait: SmolStr,
	},
	/// A wait names no goal, so nothing could meet it.
	#[error("waits on `{goal}`, a goal the factory does not hold")]
	NoSuchGoal {
		/// The goal named.
		goal: SmolStr,
	},
}

/// What a goal waits on: another goal, one phase of it, or the operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GoalWait<'a> {
	/// The goal waited on, by name.
	pub goal: &'a str,
	/// Its phase, `None` for the whole goal.
	pub phase: Option<&'a str>,
}

impl<'a> GoalWait<'a> {
	/// Read `wait`, ie `software-factory 3.15` or `folders`.
	///
	/// ## Errors
	/// Errors where it is anything but a goal and at most one phase.
	pub fn parse(wait: &'a str) -> Result<Self, GoalFault> {
		let mut words = wait.split_whitespace();
		match (words.next(), words.next(), words.next()) {
			(Some(goal), phase, None) => Self { goal, phase }.xok(),
			_ => Err(GoalFault::NoWait { wait: wait.into() }),
		}
	}
}

impl core::fmt::Display for GoalWait<'_> {
	fn fmt(&self, fmt: &mut core::fmt::Formatter) -> core::fmt::Result {
		write!(fmt, "{}", self.goal)?;
		match self.phase {
			Some(phase) => write!(fmt, " {phase}"),
			None => Ok(()),
		}
	}
}

/// Every goal a package's documents declare, by its document's path.
#[derive(Debug, Default, Clone)]
pub struct Goals {
	goals: Vec<(PlanIndex, Goal)>,
	/// Why each goal whose document does not read does not, by its document.
	unread: HashMap<FwdPath, Vec<GoalFault>>,
}

impl Goals {
	/// The goals of `package`, read off its record with no document fetched. A
	/// plan declaring no `[Goal]` is one with nothing known of it, and so is
	/// one that does not read, which [`faults`](Self::faults) says of it.
	pub fn read(package: &LoadedPackage) -> Self {
		let mut unread = HashMap::<FwdPath, Vec<GoalFault>>::default();
		let mut fault = |document: &FwdPath, reason: SmolStr| {
			unread
				.entry(document.clone())
				.or_default()
				.push(GoalFault::Unread { reason });
		};
		// a page naming the refusal stands in for a document that failed to
		// compile, and declares nothing
		let warnings = package.body().try_get::<CompileWarnings>();
		let unknown = warnings.as_ref().err().map(ToString::to_string);
		for warning in warnings.ok().flatten().unwrap_or_default().0 {
			if let CompileWarning::FailedDocument {
				document, reason, ..
			} = warning
			{
				fault(&document, reason);
			}
		}
		let mut goals = Vec::new();
		for (document, scene) in package.files().scenes() {
			let Some(plan) = PlanIndex::parse(document) else {
				continue;
			};
			let goal = scene
				.meta
				.0
				.get(Goal::DEF.as_str())
				.map(|value| value.clone().into_registered::<Goal>())
				.transpose()
				.unwrap_or_else(|err| {
					fault(document, format!("`[Goal]`: {err}").into());
					// a refused table still says the document compiled
					Some(default())
				});
			// which documents failed is not known
			if goal.is_none()
				&& let Some(reason) = &unknown
			{
				let reason = format!(
					"it declares no `[Goal]`, or failed to compile: {reason}"
				);
				fault(document, reason.into());
			}
			goals.push((plan, goal.unwrap_or_default()));
		}
		Self {
			unread,
			..Self::new(goals)
		}
	}

	/// The goals given, in path order.
	pub fn new(mut goals: Vec<(PlanIndex, Goal)>) -> Self {
		goals.sort_by(|left, right| left.0.document.cmp(&right.0.document));
		Self {
			goals,
			unread: default(),
		}
	}

	/// Each goal with its plan, in path order.
	pub fn iter(&self) -> impl Iterator<Item = &(PlanIndex, Goal)> {
		self.goals.iter()
	}

	/// The goal named `name`.
	pub fn find(&self, name: &str) -> Option<&(PlanIndex, Goal)> {
		self.iter().find(|(plan, _)| plan.name() == name)
	}

	/// The child goals of the goal named `name`.
	pub fn children(
		&self,
		name: &str,
	) -> impl Iterator<Item = &(PlanIndex, Goal)> {
		self.iter()
			.filter(move |(_, goal)| goal.parent.as_deref() == Some(name))
	}

	/// The goals in `state`.
	pub fn in_state(
		&self,
		state: PlanState,
	) -> impl Iterator<Item = &(PlanIndex, Goal)> {
		self.iter().filter(move |(plan, _)| plan.state == state)
	}

	/// The goals whose phase can begin or go on: approved or started, saying
	/// what they wait on, with every wait met.
	///
	/// ## Errors
	/// Errors where a wait does not read or names a goal the package does
	/// not hold, which would otherwise wait forever unseen.
	pub fn ready(&self) -> Result<Vec<&(PlanIndex, Goal)>> {
		let mut ready = Vec::new();
		for entry in self.iter().filter(|(plan, _)| {
			matches!(plan.state, PlanState::Approved | PlanState::Started)
		}) {
			if entry.1.waits.is_none() {
				continue;
			}
			if self.unmet(entry)?.is_empty() {
				ready.push(entry);
			}
		}
		ready.xok()
	}

	/// What the goal still waits on, nothing where it does not say.
	///
	/// ## Errors
	/// Errors as [`ready`](Self::ready) does, at the first such wait
	/// ([`faults`](Self::faults) names every one).
	pub fn unmet<'a>(
		&self,
		(_, goal): &'a (PlanIndex, Goal),
	) -> Result<Vec<GoalWait<'a>>, GoalFault> {
		let mut unmet = Vec::new();
		for wait in goal.waits.iter().flatten() {
			let wait = GoalWait::parse(wait)?;
			if !self.is_met(&wait)? {
				unmet.push(wait);
			}
		}
		unmet.xok()
	}

	/// Every mistake in the goal's document: why it does not read, and each
	/// wait that is none or names no goal.
	pub fn faults(&self, (plan, goal): &(PlanIndex, Goal)) -> Vec<GoalFault> {
		self.unread
			.get(&plan.document)
			.into_iter()
			.flatten()
			.cloned()
			.chain(goal.waits.iter().flatten().filter_map(|wait| {
				GoalWait::parse(wait)
					.and_then(|wait| self.is_met(&wait))
					.err()
			}))
			.collect()
	}

	/// Whether `wait` is over: its goal completed or its phase merged, and
	/// never so for the [operator](Goal::OPERATOR)'s.
	fn is_met(&self, wait: &GoalWait) -> Result<bool, GoalFault> {
		if wait.goal == Goal::OPERATOR {
			return false.xok();
		}
		let (plan, held) =
			self.find(wait.goal).ok_or_else(|| GoalFault::NoSuchGoal {
				goal: wait.goal.into(),
			})?;
		(plan.state == PlanState::Completed
			|| wait.phase.is_some_and(|phase| {
				held.merged.iter().any(|merged| merged == phase)
			}))
		.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn goal(path: &str, goal: Goal) -> (PlanIndex, Goal) {
		let path = FwdPath::new(path).unwrap();
		(PlanIndex::parse(&path).unwrap(), goal)
	}

	fn waiting(on: &str) -> Goal {
		Goal {
			waits: Some(vec![on.into()]),
			..default()
		}
	}

	fn factory() -> Goals {
		Goals::new(vec![
			goal("plans/started/factory/index.md", Goal {
				waits: Some(default()),
				merged: vec!["3.16".into(), "3.15".into()],
				..default()
			}),
			// met by a phase that is not the last merged
			goal("plans/started/dashboard/index.md", waiting("factory 3.15")),
			goal("plans/approved/tick/index.md", waiting("factory 3.17")),
			goal("plans/approved/voice/index.md", waiting("folders")),
			goal("plans/approved/whole/index.md", waiting("factory")),
			goal("plans/approved/kiosk/index.md", waiting("operator")),
			// nobody has said what it waits on
			goal("plans/approved/unsaid/index.md", default()),
			goal("plans/completed/folders/index.md", default()),
			goal("plans/blocked/errors/index.md", default()),
		])
	}

	#[beet_core::test]
	fn lists_what_is_ready() {
		factory()
			.ready()
			.unwrap()
			.into_iter()
			.map(|(plan, _)| plan.name())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["voice", "dashboard", "factory"]);
	}

	#[beet_core::test]
	fn refuses_a_wait_on_no_goal() {
		Goals::new(vec![goal(
			"plans/approved/chat/index.md",
			waiting("elsewhere 2"),
		)])
		.ready()
		.unwrap_err()
		.to_string()
		.xpect_contains(
			"waits on `elsewhere`, a goal the factory does not hold",
		);
		GoalWait::parse("factory phase 3")
			.unwrap_err()
			.to_string()
			.xpect_contains("which is no wait");
	}

	fn read(text: &str) -> Result<Goal> {
		let mut world = (
			AsyncPlugin,
			beet_router::prelude::RouterPlugin,
			FactoryPlugin,
		)
			.into_world();
		GoalReader::from_world(&mut world).read(text)
	}

	#[beet_core::test]
	fn reads_the_frontmatter() {
		read("+++\n[Goal]\nphase = \"3.10\"\nverb = \"build\"\nrunner = \"r7\"\nrepositories = [\"beet\", \"beet_linux\"]\nwaits = [\"factory 3.15\"]\n+++\n\n# A\n")
			.unwrap()
			.xpect_eq(Goal {
				phase: Some("3.10".into()),
				verb: Some("build".into()),
				runner: Some("r7".into()),
				repositories: vec!["beet".into(), "beet_linux".into()],
				..waiting("factory 3.15")
			});
		read("# A\n").unwrap().xpect_eq(Goal::default());
	}

	#[beet_core::test]
	fn refuses_an_unknown_field_by_name() {
		read("+++\n[Goal]\nphase = \"3\"\nrunning_in = \"r7\"\n+++\n")
			.unwrap_err()
			.to_string()
			.xpect_contains("running_in");
	}
}
