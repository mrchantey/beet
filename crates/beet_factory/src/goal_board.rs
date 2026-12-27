//! [`GoalBoard`]: every goal the factory holds, a column for each state.
use crate::prelude::*;
use beet_router::prelude::*;
use beet_scene::prelude::*;

/// Every goal under its state, a column each from proposed to completed, a
/// card naming its phase, its runner and what it still waits on, or where it
/// is approved that it is ready for a runner. A child goal sits beneath its parent where both are in one
/// state, else in its own state's column naming its parent.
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
	registry: Res<AppTypeRegistry>,
) -> Result<impl Bundle> {
	let cx = stack.current()?;
	let linked = linked.get(cx.route())?;
	let goals =
		Goals::read(linked.package().files().scenes(), &registry.read());
	let served = pages.pages(cx.router());
	let columns = PlanState::ALL
		.into_iter()
		.map(|state| {
			let cards = goals
				.in_state(state)
				.filter(|entry| !goals.is_nested(entry))
				.map(|entry| {
					Card::new(entry, &goals, &|plan| {
						served.get(&plan.document).map(DocumentPage::url)
					})
					.markup()
				})
				.collect::<Vec<_>>();
			let heading = format!(
				"{} ({})",
				state.as_str(),
				goals.in_state(state).count()
			);
			let body = rsx! { <h3>{heading}</h3><ul>{cards}</ul> };
			Snippet::from_bundle((
				Element::new("section"),
				Classes::new([GOAL_COLUMN]),
				body,
			))
		})
		.collect::<Vec<_>>();
	let board = Snippet::from_bundle((
		Element::new("div"),
		Classes::new([GOAL_BOARD]),
		rsx! { {columns} },
	));
	rsx! { {board} }.xok()
}

/// A goal as the board shows it, the child goals sharing its state beneath.
struct Card {
	link: GoalLink,
	/// What it is doing, a line each.
	lines: Vec<String>,
	children: Vec<Card>,
}

impl Card {
	fn new(
		entry: &(PlanIndex, Goal),
		goals: &Goals,
		url: &dyn Fn(&PlanIndex) -> Option<String>,
	) -> Self {
		let (plan, goal) = entry;
		let mut lines = Vec::new();
		if let Some(phase) = &goal.phase {
			let verb = goal
				.verb
				.as_ref()
				.map(|verb| format!(" ({verb})"))
				.unwrap_or_default();
			lines.push(format!("phase {phase}{verb}"));
		}
		if let Some(runner) = &goal.runner {
			let machine = goal
				.machine
				.as_ref()
				.map(|machine| format!(" on {machine}"))
				.unwrap_or_default();
			lines.push(format!("{runner}{machine}"));
		}
		// a goal or a wait that does not read is shown on its own card, the
		// rest of the board standing
		match goals.unmet(entry) {
			_ if let Some(err) = goals.unread(plan) => {
				lines.push(format!("goal not read: {err}"));
			}
			Ok(unmet) if !unmet.is_empty() => {
				let unmet = unmet
					.iter()
					.map(ToString::to_string)
					.collect::<Vec<_>>()
					.join(", ");
				lines.push(format!("waits on {unmet}"));
			}
			// a runner's goal is in hand, one awaiting a runner ready for it
			Ok(_) if plan.state == PlanState::Approved => {
				let said = match goal.waits {
					Some(_) => "ready",
					None => "waits not said",
				};
				lines.push(said.into());
			}
			Ok(_) => {}
			Err(err) => lines.push(err.to_string()),
		}
		if let Some(parent) = &goal.parent
			&& !goals.is_nested(entry)
		{
			lines.push(format!("part of {parent}"));
		}
		Self {
			link: GoalLink::new(plan, url(plan)),
			lines,
			children: goals
				.children(plan.name())
				.filter(|child| goals.is_nested(child))
				.map(|child| Self::new(child, goals, url))
				.collect(),
		}
	}

	fn markup(self) -> Snippet {
		let link = self.link.markup();
		let lines = self
			.lines
			.into_iter()
			.map(|line| rsx! { <div>{line}</div> })
			.collect::<Vec<_>>();
		let children = (!self.children.is_empty()).then(|| {
			let cards = self
				.children
				.into_iter()
				.map(Self::markup)
				.collect::<Vec<_>>();
			rsx! { <ul>{cards}</ul> }
		});
		Snippet::from_bundle(rsx! { <li>{link}{lines}{children}</li> })
	}
}
