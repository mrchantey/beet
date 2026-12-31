//! [`GoalBoard`]: every goal the factory holds, a column for each state.
use crate::prelude::*;
use beet_project::prelude::*;
use beet_router::prelude::*;
use beet_scene::prelude::*;

/// Every goal under its state, a column each from proposed to completed, a
/// [card](BoardCard) naming its phase, its runner, the goal it is part of and
/// what it still waits on, or that it is ready for a runner. One whose
/// document has a mistake in it is broken, its card saying each.
///
/// ```bsx
/// <GoalBoard/>
/// ```
///
/// Read off the package record as the page builds, so a refresh is enough.
#[template(system)]
pub fn GoalBoard(
	stack: Res<RequestContextStack>,
	linked: LinkedPackageQuery,
	pages: DocumentPages,
) -> Result<impl Bundle> {
	let cx = stack.current()?;
	let goals = Goals::read(linked.get(cx.route())?.package());
	let served = pages.pages(cx.router());
	let board = PlanState::ALL
		.into_iter()
		.fold(CardColumns::default(), |columns, state| {
			let cards = goals
				.in_state(state)
				.map(|entry| {
					GoalCard {
						entry,
						goals: &goals,
						served: &served,
					}
					.markup()
				})
				.collect();
			columns.with_column(state.as_str(), None, cards)
		})
		.markup();
	rsx! { {board} }.xok()
}

/// A goal as the board shows it.
struct GoalCard<'a> {
	entry: &'a (PlanIndex, Goal),
	goals: &'a Goals,
	/// The page of each document served.
	served: &'a HashMap<FwdPath, DocumentPage>,
}

impl GoalCard<'_> {
	fn markup(self) -> Snippet {
		let (plan, goal) = self.entry;
		let faults = self.goals.faults(self.entry);
		let unmet = self.goals.unmet(self.entry).unwrap_or_default();
		let link = GoalLink::new(plan, self.served);
		let state = match faults.is_empty() {
			true => Self::state(plan.state, goal, &unmet),
			false => IssueState::Broken,
		};
		let mut card = BoardCard::new(link.name, state);
		if let Some(url) = link.url {
			card = card.with_url(url);
		}
		if state == IssueState::Broken {
			card = card.with_path(plan.document.clone());
		}
		if let Some(phase) = &goal.phase {
			card = card.with_progress(match &goal.verb {
				Some(verb) => format!("phase {phase} ({verb})"),
				None => format!("phase {phase}"),
			});
		}
		if let Some(runner) = &goal.runner {
			let runner = match &goal.machine {
				Some(machine) => format!("{runner} on {machine}"),
				None => runner.to_string(),
			};
			card = card.with_holder(rsx! { {runner} });
		}
		card.with_notes(
			faults
				.into_iter()
				.map(|fault| {
					let fault = fault.to_string();
					rsx! { {fault} }
				})
				.chain(unmet.iter().map(|wait| self.wait(wait))),
		)
		// one nobody has said is never ready, however little it waits on
		.with_notes(
			(state == IssueState::Blocked
				&& plan.state == PlanState::Approved
				&& goal.waits.is_none())
			.then(|| rsx! { "Nobody has said what it waits on" }),
		)
		.with_notes(goal.parent.as_ref().map(|parent| {
			rsx! { "Part of " {self.link(parent)} }
		}))
		.markup()
	}

	/// Where a goal with no mistake in it stands, as any piece of work does:
	/// an approved one is ready for a runner once what it waits on is said and
	/// over, and a wait stops a started one too.
	fn state(plan: PlanState, goal: &Goal, unmet: &[GoalWait]) -> IssueState {
		match plan {
			PlanState::Completed => IssueState::Done,
			PlanState::Proposed => IssueState::Draft,
			PlanState::Blocked => IssueState::Blocked,
			_ if !unmet.is_empty() => IssueState::Blocked,
			PlanState::Approved if goal.waits.is_none() => IssueState::Blocked,
			PlanState::Approved => IssueState::Ready,
			PlanState::Started => IssueState::InProgress,
		}
	}

	/// What the goal waits on, its goal linked.
	fn wait(&self, wait: &GoalWait) -> Snippet {
		if wait.goal == Goal::OPERATOR {
			return rsx! { "Waits on the operator" };
		}
		let phase = wait
			.phase
			.map(|phase| format!(" {phase}"))
			.unwrap_or_default();
		rsx! { "Waits on " {self.link(wait.goal)} {phase} }
	}

	/// The goal called `name`, linked where it is held.
	fn link(&self, name: &str) -> Snippet {
		GoalLink::named(name, self.goals, self.served).markup()
	}
}
