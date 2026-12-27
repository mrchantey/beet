//! [`Goal`]: a goal's state as its document's frontmatter declares it, and
//! [`Goals`], every goal a package holds, which answers what is ready.
use crate::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;
use bevy::reflect::TypeRegistry;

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
/// merged = { "1" = 2026-12-21T21:23:21Z, "1.1" = 2026-12-22T17:59:00Z }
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
	/// When each phase merged, by its name.
	pub merged: BTreeMap<SmolStr, PrecisionDate>,
	/// The merged calls most worth the operator's eye, each a phase and its
	/// call's number, ie `3 2`, which a [`ReviewFeed`] lists first.
	pub marked: Vec<SmolStr>,
}

impl Goal {
	/// The wait on the operator's own hands, ie at a device, which no merge
	/// meets.
	pub const OPERATOR: &'static str = "operator";

	/// The merged phase the review folder `review` is of, ie `2` for
	/// `2-the-rows`, the longest where several lead its name.
	pub fn phase_of(&self, review: &str) -> Option<&SmolStr> {
		self.merged
			.keys()
			.filter(|phase| Self::is_of(review, phase))
			.max_by_key(|phase| phase.len())
	}

	/// Whether the review folder `review` is of the phase in hand.
	pub fn is_in_hand(&self, review: &str) -> bool {
		self.phase
			.as_ref()
			.is_some_and(|phase| Self::is_of(review, phase))
	}

	/// Whether the review folder `review` is of `phase`, ie `2-the-rows` of `2`.
	fn is_of(review: &str, phase: &str) -> bool {
		review
			.strip_prefix(phase)
			.is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
	}

	/// Whether the call `number` of `phase` is [marked](Self::marked).
	pub fn marks(&self, phase: &str, number: u32) -> bool {
		let call = format!("{phase} {number}");
		self.marked.iter().any(|marked| *marked == call)
	}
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
		match Frontmatter::extract(text)? {
			Some(frontmatter) => {
				frontmatter.get::<Goal>(&self.0)?.unwrap_or_default().xok()
			}
			None => Goal::default().xok(),
		}
	}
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
	pub fn parse(wait: &'a str) -> Result<Self> {
		let mut words = wait.split_whitespace();
		match (words.next(), words.next(), words.next()) {
			(Some(goal), phase, None) => Self { goal, phase }.xok(),
			_ => bevybail!(
				"`{wait}` is no wait, which names a goal and its phase, ie `software-factory 3.15`"
			),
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
	/// Why each goal that does not read does not, by its document. It is held
	/// as one with nothing known of it, so is never ready and meets no wait.
	unread: BTreeMap<FwdPath, String>,
}

impl Goals {
	/// The goals among `scenes`, read off the package record with no
	/// document fetched. A plan declaring no `[Goal]` is one with nothing
	/// known of it, as is one that does not read, said by
	/// [`unread`](Self::unread).
	pub fn read<'a>(
		scenes: impl IntoIterator<Item = (&'a FwdPath, &'a SceneRef)>,
		registry: &TypeRegistry,
	) -> Self {
		let mut goals = Vec::new();
		let mut unread = BTreeMap::new();
		for (document, scene) in scenes {
			let Some(plan) = PlanIndex::parse(document) else {
				continue;
			};
			let goal =
				FrontmatterMirror::new(document.clone(), &scene.meta, registry)
					.map(|mirror| mirror.get::<Goal>().cloned());
			let why = match &goal {
				Err(err) => Some(err.to_string()),
				// one whose fields do not fit is compiled to a page saying
				// why, its record declaring nothing, and a plan in either
				// state says what it waits on or its runner
				Ok(None)
					if matches!(
						plan.state,
						PlanState::Approved | PlanState::Started
					) =>
				{
					Some("its page says why, or it declares none".into())
				}
				Ok(_) => None,
			};
			if let Some(why) = why {
				unread.insert(document.clone(), why);
			}
			let goal = goal.ok().flatten().unwrap_or_default();
			goals.push((plan, goal));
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

	/// Why `plan`'s goal does not read, `None` where it does.
	pub fn unread(&self, plan: &PlanIndex) -> Option<&str> {
		self.unread.get(&plan.document).map(String::as_str)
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

	/// Whether the goal's parent is in the state it is, so a board shows it
	/// beneath its parent. Never so for a goal its own ancestor, which would
	/// otherwise be shown nowhere.
	pub fn is_nested(&self, (plan, goal): &(PlanIndex, Goal)) -> bool {
		let mut seen = vec![plan.name()];
		let mut parent = goal.parent.as_deref();
		while let Some((above, held)) = parent.and_then(|name| self.find(name))
		{
			if seen.contains(&above.name()) {
				return false;
			}
			seen.push(above.name());
			parent = held.parent.as_deref();
		}
		goal.parent
			.as_deref()
			.and_then(|name| self.find(name))
			.is_some_and(|(parent, _)| parent.state == plan.state)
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
	/// Errors as [`ready`](Self::ready) does.
	pub fn unmet<'a>(
		&self,
		(plan, goal): &'a (PlanIndex, Goal),
	) -> Result<Vec<GoalWait<'a>>> {
		let mut unmet = Vec::new();
		for wait in goal.waits.iter().flatten() {
			let wait = GoalWait::parse(wait)?;
			if wait.goal == Goal::OPERATOR {
				unmet.push(wait);
				continue;
			}
			let (other, held) = self.find(wait.goal).ok_or_else(|| {
				bevyhow!(
					"`{}` waits on `{}`, a goal the factory does not hold",
					plan.name(),
					wait.goal
				)
			})?;
			let met = other.state == PlanState::Completed
				|| wait
					.phase
					.is_some_and(|phase| held.merged.contains_key(phase));
			if !met {
				unmet.push(wait);
			}
		}
		unmet.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn goal(path: &str, goal: Goal) -> (PlanIndex, Goal) {
		let path = FwdPath::new(path).unwrap();
		(PlanIndex::parse(&path).unwrap(), goal)
	}

	fn merged(phases: &[&str]) -> BTreeMap<SmolStr, PrecisionDate> {
		phases
			.iter()
			.map(|phase| {
				let date =
					PrecisionDate::parse("2026-12-21T21:23:21Z").unwrap();
				((*phase).into(), date)
			})
			.collect()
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
				merged: merged(&["3.16", "3.15"]),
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
		.xpect_contains("`chat` waits on `elsewhere`");
		GoalWait::parse("factory phase 3")
			.unwrap_err()
			.to_string()
			.xpect_contains("is no wait");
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
		read("+++\n[Goal]\nphase = \"3.10\"\nverb = \"build\"\nrunner = \"r7\"\nrepositories = [\"beet\", \"beet_linux\"]\nwaits = [\"factory 3.15\"]\nmerged = { \"3.9\" = 2026-12-21T21:23:21Z }\n+++\n\n# A\n")
			.unwrap()
			.xpect_eq(Goal {
				phase: Some("3.10".into()),
				verb: Some("build".into()),
				runner: Some("r7".into()),
				repositories: vec!["beet".into(), "beet_linux".into()],
				merged: merged(&["3.9"]),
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
